## ADDED Requirements

### Requirement: Screenshots in a problem report

The "Report a problem" dialog SHALL let the user attach up to 3 images by pasting, dragging or
choosing a file, show each as a removable thumbnail, refuse files that are not images, and send the
images with the report after shrinking the longer side to at most 1920 px.

#### Scenario: Paste a screenshot
- **WHEN** the user takes a screenshot and presses Ctrl+V (⌘V on macOS) in the dialog
- **THEN** a thumbnail appears and the counter shows "1 / 3"

#### Scenario: A fourth image
- **WHEN** 3 images are already attached
- **THEN** the drop area is hidden and another pasted image is not added

#### Scenario: Not an image
- **WHEN** the user drops a text file
- **THEN** the dialog says only images can be attached and nothing is added

#### Scenario: Screenshots reach the manager
- **WHEN** the user sends a report with screenshots
- **THEN** the manager accepts the larger body, keeps only PNG, JPEG, GIF or WebP images of at most
  4 MB each, and forwards them with the redacted report
