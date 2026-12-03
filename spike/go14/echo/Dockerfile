FROM python:3.12-slim
RUN pip install --no-cache-dir h2
WORKDIR /app
COPY server.py /app/server.py
EXPOSE 8081 8082
CMD ["python", "-u", "/app/server.py"]
