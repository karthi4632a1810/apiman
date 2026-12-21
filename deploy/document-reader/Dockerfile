FROM python:3.12-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils tesseract-ocr tesseract-ocr-eng tesseract-ocr-tam ffmpeg && rm -rf /var/lib/apt/lists/*
COPY reader.py /reader.py
USER 65534:65534
CMD ["python", "-B", "/reader.py"]
