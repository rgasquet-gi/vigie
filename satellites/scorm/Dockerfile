# SPDX-License-Identifier: Apache-2.0
# Satellite « Modules SCORM » : bibliothèque standard de Python uniquement.
# Image Chainguard : minimale, reconstruite chaque jour, sans shell ni gestionnaire de paquets.
FROM cgr.dev/chainguard/python:latest
WORKDIR /app
COPY app.py /app/app.py
ENV PORT=8000 CONTENT_PORT=8001 DATA_DIR=/data PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1
EXPOSE 8000 8001
USER 65532:65532
ENTRYPOINT ["python", "/app/app.py"]
