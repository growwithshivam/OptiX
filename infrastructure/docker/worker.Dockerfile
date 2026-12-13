# syntax=docker/dockerfile:1
# Shared image recipe for ai-worker and media-worker (SERVICE build arg).
FROM python:3.12-slim
ARG SERVICE
ARG MODULE
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 PIP_DISABLE_PIP_VERSION_CHECK=1
# media-worker: ffmpeg/ffprobe, espeak-ng (local TTS) and fonts for programmatic visuals.
ARG APT_PACKAGES=""
RUN if [ -n "$APT_PACKAGES" ]; then apt-get update && apt-get install -y --no-install-recommends $APT_PACKAGES \
      && rm -rf /var/lib/apt/lists/*; fi && useradd -r -u 10001 app
WORKDIR /app
COPY backend/packages/worker-sdk/requirements.lock /tmp/requirements.lock
RUN pip install --no-cache-dir --root-user-action=ignore -r /tmp/requirements.lock
COPY backend/services/${SERVICE} /tmp/svc/
RUN if [ -f /tmp/svc/requirements.lock ]; then pip install --no-cache-dir --root-user-action=ignore \
      -r /tmp/svc/requirements.lock; fi && rm -rf /tmp/svc
COPY backend/packages/worker-sdk /tmp/worker-sdk
RUN pip install --no-cache-dir --root-user-action=ignore --no-deps /tmp/worker-sdk && rm -rf /tmp/worker-sdk
COPY backend/prompts /app/prompts
COPY backend/services/${SERVICE}/${MODULE} /app/${MODULE}
ENV PROMPTS_DIR=/app/prompts
ENV APP_MODULE=${MODULE}.main:app
USER app
EXPOSE 8000
CMD ["sh", "-c", "exec uvicorn \"$APP_MODULE\" --host 0.0.0.0 --port 8000 --no-access-log"]
