# PostgreSQL 9.0, the oldest that Raptor supports. Its official image is in a
# format that Docker cannot read any more, so this builds it from source.
#
# Without TLS: 9.0 knows only ciphers that Raptor's TLS library refuses.
ARG IMAGE
FROM ${IMAGE} AS build
RUN apt-get update -qq && apt-get install -y -qq gcc make curl bzip2 ca-certificates libc6-dev >/dev/null
ARG URL=https://ftp.postgresql.org/pub/source/v9.0.23/postgresql-9.0.23.tar.bz2
ARG SUM
RUN curl -fsSL "$URL" -o /pg.tar.bz2 && echo "$SUM  /pg.tar.bz2" | sha256sum -c - \
    && mkdir /src && tar xjf /pg.tar.bz2 -C /src --strip-components=1
WORKDIR /src
# It is older than 64-bit ARM, and has no spinlocks for it.
RUN cp /usr/share/misc/config.guess /usr/share/misc/config.sub config/ 2>/dev/null || true; \
    ./configure --prefix=/pg --without-readline --without-zlib --disable-spinlocks \
      --build="$(uname -m)-unknown-linux-gnu" \
      CFLAGS="-O1 -std=gnu89 -fwrapv -fno-strict-aliasing -fno-aggressive-loop-optimizations -w" \
      >/tmp/log 2>&1 && make -j4 >>/tmp/log 2>&1 && make install >>/tmp/log 2>&1 \
    || { grep -n 'rror' /tmp/log | head -20; exit 1; }

FROM ${IMAGE}
COPY --from=build /pg /usr/local
RUN ldconfig && useradd --create-home postgres
COPY start.sh /start.sh
USER postgres
CMD ["bash", "/start.sh"]
