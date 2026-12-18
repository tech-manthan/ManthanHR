FROM python:3.12-slim
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY hr_agent ./hr_agent
# Downloads the voice-activity model once, at build time.
RUN python -m hr_agent.main download-files || true
RUN useradd --system --home /app agent && chown -R agent /app
USER agent
ENV PYTHONUNBUFFERED=1
CMD ["python", "-m", "hr_agent.main", "start"]
