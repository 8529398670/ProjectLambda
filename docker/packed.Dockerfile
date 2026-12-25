# Built by docker/pack.sh, with the folder of one app as the context: the host and its runner of
# this machine, and that app. There is one container for all of it.
ARG HOST=projectlambda:latest
ARG RUNNER=projectlambda-runner:latest
FROM ${HOST} AS host

FROM ${RUNNER}
USER 0:0
# The host sends alerts with curl, and has to know which sites are real.
RUN apk add --no-cache curl ca-certificates \
 && addgroup -S -g 10001 host \
 && adduser -S -D -H -u 10001 -G host -h /app -s /sbin/nologin host \
 && mkdir -p /app/config /app/data \
 && printf '#!/bin/sh\nexec /app/runner packed "$@"\n' >/usr/local/bin/host \
 && chmod 755 /usr/local/bin/host
COPY --from=host /app/host /app/host
# All can read it, and nobody but root can change it.
COPY --chown=0:0 . /app/pack/
WORKDIR /app
VOLUME /app/data
EXPOSE 7363
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --start-interval=1s --retries=3 \
	CMD ["/app/runner", "packed", "health"]
# It is root only to hand out what is in the data folder and to start the two others, which are not.
ENTRYPOINT ["/app/runner", "packed"]
CMD ["serve"]
