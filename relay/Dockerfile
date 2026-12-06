FROM node:20-alpine
WORKDIR /app
COPY server.mjs .
RUN mkdir /data && chown node /data
USER node
EXPOSE 8787
CMD ["node", "server.mjs"]
