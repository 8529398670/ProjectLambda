FROM python:3.14-alpine3.24
RUN apk add --no-cache ffmpeg
RUN pip install --no-cache-dir humanize==4.13.0
WORKDIR /lambda
COPY . .
