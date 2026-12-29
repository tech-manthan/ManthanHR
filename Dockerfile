# Builds the web app and the hr-server binary into one small image.
FROM node:22-bookworm-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY config ./config
RUN cargo build --release -p hr_server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 ffmpeg tesseract-ocr tesseract-ocr-eng tesseract-ocr-hin poppler-utils && rm -rf /var/lib/apt/lists/* \
 && useradd --system --home /app hr
WORKDIR /app
COPY --from=build /src/target/release/hr-server /usr/local/bin/hr-server
COPY config ./config
COPY --from=web /web/dist ./web
RUN mkdir -p /app/data && chown hr /app/data
USER hr
ENV HR_OCR=true HR_BIND=0.0.0.0:8080 HR_DATA_DIR=/app/data HR_DEFAULTS_FILE=/app/config/defaults.toml HR_WEB_DIR=/app/web
EXPOSE 8080
CMD ["hr-server", "serve"]
