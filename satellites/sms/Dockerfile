# SPDX-License-Identifier: Apache-2.0
# Satellite « Simulations SMS » : bibliothèque standard de Python uniquement.
FROM gcr.io/distroless/python3-debian12:nonroot
WORKDIR /app
COPY app.py /app/app.py
ENV PORT=8000 DATA_DIR=/data PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1
EXPOSE 8000
USER 65532:65532
ENTRYPOINT ["python3", "/app/app.py"]
