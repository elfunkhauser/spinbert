FROM node:24-bookworm-slim@sha256:873f586f3794f52281bd039bf02c048a0be08fde619338f9941bad1eb6b34530

WORKDIR /app
COPY client.ts main.mjs register-webhook.mjs service.mjs uploads.mjs ./
RUN install -d -o node -g node -m 0700 /data

ENV SPINBERT_STRAVA_HOST=0.0.0.0 \
    SPINBERT_STRAVA_DATABASE=/data/strava.sqlite
EXPOSE 8787

USER node
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["node", "-e", "const port = Number(process.env.SPINBERT_STRAVA_PORT ?? process.env.PORT ?? 8787); fetch('http://127.0.0.1:' + port + '/', { redirect: 'manual' }).then(response => process.exit(response.status < 500 ? 0 : 1)).catch(() => process.exit(1));"]
CMD ["node", "main.mjs"]
