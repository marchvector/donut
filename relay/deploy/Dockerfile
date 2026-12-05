# syntax=docker/dockerfile:1
# The relay's Node server (README.md, "Node server"). From relay/:
#   docker build -f deploy/Dockerfile -t donut-relay .
#   docker run -d --name donut-relay --restart unless-stopped -p 127.0.0.1:8787:8787 \
#     -v donut-relay-data:/data -v /etc/donut-relay/keys:/keys:ro \
#     -e APNS_KEY_FILE=/keys/AuthKey.p8 -e APNS_KEY_ID=XXXXXXXXXX -e APNS_TEAM_ID=XXXXXXXXXX \
#     -e FCM_SERVICE_ACCOUNT_FILE=/keys/service-account.json --read-only --cap-drop ALL donut-relay
# Put a TLS proxy (Caddy, nginx) in front of 127.0.0.1:8787.

FROM node:22-bookworm-slim AS build
WORKDIR /relay
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts
COPY tsconfig.json tsconfig.node.json ./
COPY src ./src
RUN npx tsc --noEmit -p tsconfig.node.json && npx esbuild src/node/main.ts --bundle --platform=node --target=node20 --format=esm --outfile=dist/relay-node.mjs

FROM node:22-bookworm-slim
COPY --from=build /relay/dist/relay-node.mjs /app/relay-node.mjs
RUN mkdir -p /data && chown node:node /data
USER node
ENV RELAY_HOST=0.0.0.0 RELAY_PORT=8787 RELAY_DATA=/data/relay-store.json NODE_ENV=production
EXPOSE 8787
VOLUME ["/data"]
CMD ["node", "/app/relay-node.mjs"]
