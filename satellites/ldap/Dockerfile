# SPDX-License-Identifier: Apache-2.0
# Satellite « Synchronisation LDAP » : Python et ldap3 (pur Python).
FROM cgr.dev/chainguard/python:latest-dev AS build
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir --target /app/deps -r requirements.txt

FROM cgr.dev/chainguard/python:latest
WORKDIR /app
COPY --from=build /app/deps /app/deps
COPY app.py /app/app.py
ENV PORT=8000 DATA_DIR=/data PYTHONPATH=/app/deps PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1
EXPOSE 8000
USER 65532:65532
ENTRYPOINT ["python", "/app/app.py"]
