// Some networks block a server's usual HTTPS port (443) but let its alternate port (8443) through:
// a company firewall did this to OPS, so colleagues in that office could not reach it at all.
// For the servers listed in CMM_ALT_PORT_HOSTS, when 443 cannot be reached and 8443 can, connect to 8443 instead.
// Only the TCP port changes: the address in the URL stays the same, so TLS still checks the
// server's own name, the Host header and the sign-in settings still name the server as it names
// itself, and a token issued for https://host/mcp is still sent to https://host/mcp.
// Every other server is resolved exactly as before, with no extra check and no extra wait.
use std::collections::HashMap;
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// Servers known to answer on 8443 exactly as on 443: comma-separated host names from the
// CMM_ALT_PORT_HOSTS environment variable or, in a release build, the repository secret of the same
// name, so company addresses stay out of this repository (as the recommended-servers list does).
fn alternate_port_hosts() -> &'static [String] {
    static HOSTS: OnceLock<Vec<String>> = OnceLock::new();
    HOSTS.get_or_init(|| {
        if cfg!(test) {
            return vec!["ops.example".to_string()];
        }
        let list = std::env::var("CMM_ALT_PORT_HOSTS")
            .ok()
            .or_else(|| option_env!("CMM_ALT_PORT_HOSTS").map(String::from))
            .unwrap_or_default();
        list.split(',').map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).collect()
    })
}

const HTTPS: u16 = 443;
const ALTERNATE: u16 = 8443;
// The longest the check may take in all; every address and both ports are tried at once.
const PROBE: Duration = Duration::from_secs(3);
// When 8443 answers first, how much longer 443 gets before 8443 is taken.
const GRACE: Duration = Duration::from_millis(300);
// How long a choice is kept. A failed request forgets it at once (see `forget_all`), so moving to
// another network costs one failed request, not this long.
const REMEMBER: Duration = Duration::from_secs(600);

type Probe = Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>;

// The ureq resolver every HTTPS agent uses.
pub fn resolve(netloc: &str) -> io::Result<Vec<SocketAddr>> {
    let addrs: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
    let host = host_of(netloc).to_string();
    let probe: Probe = Arc::new(move |a| answers(&host, a));
    Ok(route(netloc, addrs, &probe))
}

fn host_of(netloc: &str) -> &str {
    netloc.rsplit_once(':').map(|(h, _)| h).unwrap_or(netloc)
}

// Whether a secure connection to `host` at `addr` can be set up. Opening the connection is not
// enough: a firewall seen in an office let the connection to 443 open and then cut it as soon as the
// secure connection started, so a check that stopped at opening took 443 and every request failed.
fn answers(host: &str, addr: SocketAddr) -> bool {
    let Ok(stream) = TcpStream::connect_timeout(&addr, PROBE) else { return false };
    let _ = stream.set_read_timeout(Some(PROBE));
    let _ = stream.set_write_timeout(Some(PROBE));
    let Ok(connector) = native_tls::TlsConnector::new() else { return true };
    connector.connect(host, stream).is_ok()
}

// Drops every remembered choice, so the next request checks the ports again. Called when a
// request could not reach its server: the computer may have moved to another network.
pub fn forget_all() {
    chosen().lock().unwrap().clear();
}

fn listed(netloc: &str) -> bool {
    let host = host_of(netloc).to_ascii_lowercase();
    alternate_port_hosts().iter().any(|h| *h == host)
}

// The addresses to connect to: unchanged, or moved to the alternate port when 443 is blocked.
// The address that answered the check goes first, so the real connection does not wait on one
// that does not answer.
fn route(netloc: &str, addrs: Vec<SocketAddr>, probe: &Probe) -> Vec<SocketAddr> {
    if addrs.is_empty() || !listed(netloc) || addrs.iter().any(|a| a.port() != HTTPS) {
        return addrs;
    }
    let Some(answered) = choose(netloc, &addrs, probe) else { return addrs };
    let port = answered.port();
    let mut out = vec![answered];
    out.extend(addrs.into_iter().map(|a| SocketAddr::new(a.ip(), port)).filter(|a| *a != answered));
    out
}

fn chosen() -> &'static Mutex<HashMap<String, (SocketAddr, Instant)>> {
    static CHOSEN: OnceLock<Mutex<HashMap<String, (SocketAddr, Instant)>>> = OnceLock::new();
    CHOSEN.get_or_init(|| Mutex::new(HashMap::new()))
}

// The address that answered, on 443 or 8443; None when nothing answered (the address is then
// left alone so the usual error is reported, and nothing is remembered).
fn choose(netloc: &str, addrs: &[SocketAddr], probe: &Probe) -> Option<SocketAddr> {
    let before = chosen().lock().unwrap().get(netloc).copied();
    if let Some((addr, at)) = before {
        if at.elapsed() < REMEMBER {
            return Some(addr);
        }
    }
    // Checked without holding the lock: a slow check must not hold up other requests.
    let answered = check(addrs, probe)?;
    let was = before.map(|(a, _)| a.port()).unwrap_or(HTTPS);
    if answered.port() != was {
        let msg = if answered.port() == ALTERNATE {
            format!("{netloc} cannot be reached on port 443; connecting on port 8443")
        } else {
            format!("{netloc} can be reached on port 443 again")
        };
        crate::util::log("network", &msg);
    }
    chosen().lock().unwrap().insert(netloc.to_string(), (answered, Instant::now()));
    Some(answered)
}

// Tries every address on both ports at once and waits at most PROBE in all. 443 wins whenever it
// answers; 8443 is taken when it answers and 443 has not answered GRACE later.
fn check(addrs: &[SocketAddr], probe: &Probe) -> Option<SocketAddr> {
    let (tx, rx) = mpsc::channel();
    let mut pending = 0;
    for a in addrs {
        for port in [HTTPS, ALTERNATE] {
            let target = SocketAddr::new(a.ip(), port);
            let (tx, probe) = (tx.clone(), probe.clone());
            std::thread::spawn(move || {
                let _ = tx.send((target, probe(target)));
            });
            pending += 1;
        }
    }
    drop(tx);
    let mut deadline = Instant::now() + PROBE;
    let mut alternate = None;
    while pending > 0 {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok((target, ok)) = rx.recv_timeout(left) else { break };
        pending -= 1;
        if !ok {
            continue;
        }
        if target.port() == HTTPS {
            return Some(target);
        }
        if alternate.is_none() {
            alternate = Some(target);
            deadline = deadline.min(Instant::now() + GRACE);
        }
    }
    alternate
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const OPS: &str = "ops.example:443";

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn probe(f: impl Fn(SocketAddr) -> bool + Send + Sync + 'static) -> Probe {
        Arc::new(f)
    }

    // The tests share the remembered choices; each starts from a clean slate.
    fn clean() -> std::sync::MutexGuard<'static, ()> {
        static SERIAL: Mutex<()> = Mutex::new(());
        let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        forget_all();
        guard
    }

    #[test]
    fn a_reachable_server_is_left_alone() {
        let _g = clean();
        let out = route(OPS, vec![addr("192.0.2.1:443")], &probe(|_| true));
        assert_eq!(out, vec![addr("192.0.2.1:443")]);
    }

    #[test]
    fn a_blocked_443_moves_to_8443_when_8443_answers() {
        let _g = clean();
        let out = route(OPS, vec![addr("192.0.2.2:443")], &probe(|a| a.port() == 8443));
        assert_eq!(out, vec![addr("192.0.2.2:8443")]);
    }

    #[test]
    fn the_address_that_answered_goes_first() {
        let _g = clean();
        let v6 = addr("[2001:db8::1]:443");
        let v4 = addr("192.0.2.9:443");
        let out = route(OPS, vec![v6, v4], &probe(|a| a == addr("192.0.2.9:8443")));
        assert_eq!(out, vec![addr("192.0.2.9:8443"), addr("[2001:db8::1]:8443")]);
    }

    #[test]
    fn nothing_changes_when_neither_port_answers_and_it_is_checked_again() {
        let _g = clean();
        let checks = Arc::new(AtomicUsize::new(0));
        let c = checks.clone();
        let p = probe(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            false
        });
        assert_eq!(route(OPS, vec![addr("192.0.2.3:443")], &p), vec![addr("192.0.2.3:443")]);
        let first = checks.load(Ordering::SeqCst);
        route(OPS, vec![addr("192.0.2.3:443")], &p);
        assert!(checks.load(Ordering::SeqCst) > first, "a total failure must not be remembered");
    }

    #[test]
    fn the_choice_is_remembered_until_a_request_fails() {
        let _g = clean();
        let checks = Arc::new(AtomicUsize::new(0));
        let c = checks.clone();
        let p = probe(move |a| {
            c.fetch_add(1, Ordering::SeqCst);
            a.port() == 8443
        });
        route(OPS, vec![addr("192.0.2.4:443")], &p);
        let first = checks.load(Ordering::SeqCst);
        assert_eq!(route(OPS, vec![addr("192.0.2.4:443")], &p), vec![addr("192.0.2.4:8443")]);
        assert_eq!(checks.load(Ordering::SeqCst), first, "the second connection reuses the choice");
        forget_all();
        route(OPS, vec![addr("192.0.2.4:443")], &p);
        assert!(checks.load(Ordering::SeqCst) > first, "after a failure the ports are checked again");
    }

    #[test]
    fn the_check_never_takes_much_longer_than_its_limit() {
        let _g = clean();
        // Every probe hangs far longer than the limit, as on a network that drops packets.
        let p = probe(|_| {
            std::thread::sleep(Duration::from_secs(30));
            false
        });
        let addrs: Vec<SocketAddr> = (1..=8).map(|i| addr(&format!("192.0.2.{i}:443"))).collect();
        let started = Instant::now();
        let out = route(OPS, addrs.clone(), &p);
        assert_eq!(out, addrs);
        assert!(started.elapsed() < PROBE + Duration::from_millis(500), "took {:?}", started.elapsed());
    }

    // The office firewall: the connection opens, then is cut before the secure connection is set up.
    #[test]
    fn a_port_that_opens_and_then_cuts_the_connection_does_not_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                drop(s);
            }
        });
        assert!(TcpStream::connect_timeout(&at, PROBE).is_ok(), "the connection itself opens");
        assert!(!answers("localhost", at), "but no secure connection can be set up");
    }

    #[test]
    fn a_port_with_nothing_listening_does_not_answer() {
        let at = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(!answers("localhost", at));
    }

    #[test]
    fn the_host_is_taken_from_the_address() {
        assert_eq!(host_of("ops.example:443"), "ops.example");
        assert_eq!(host_of("ops.example"), "ops.example");
    }

    #[test]
    fn other_servers_other_ports_and_this_computer_are_never_checked() {
        let _g = clean();
        let checks = Arc::new(AtomicUsize::new(0));
        let c = checks.clone();
        let never = probe(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            false
        });
        assert_eq!(route("github.com:443", vec![addr("192.0.2.5:443")], &never), vec![addr("192.0.2.5:443")]);
        assert_eq!(route("ops.example:8080", vec![addr("192.0.2.5:8080")], &never), vec![addr("192.0.2.5:8080")]);
        assert_eq!(route("127.0.0.1:47821", vec![addr("127.0.0.1:47821")], &never), vec![addr("127.0.0.1:47821")]);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(checks.load(Ordering::SeqCst), 0, "no port was checked");
    }
}
