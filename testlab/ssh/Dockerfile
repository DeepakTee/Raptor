# An SSH server that can also capture traffic. IMAGE is pinned in compose.yml.
ARG IMAGE
FROM ${IMAGE}
RUN apk add --no-cache openssh-server tcpdump procps \
    && adduser -D -s /bin/ash tester \
    && echo 'tester:lab-ssh-password' | chpasswd \
    && mkdir -p /run/sshd /captures
COPY sshd_config /etc/ssh/sshd_config
COPY start.sh /start.sh
CMD ["/bin/sh", "/start.sh"]
