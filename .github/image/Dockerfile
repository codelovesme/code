# Code, the C compiler `code build` links with, and curl for `code install`.
# release.yml builds it from the release's own packages, one per platform:
#
#   docker build -f .github/image/Dockerfile <folder with the unpacked package in code/>
#
# No entry point: a pipeline runs a shell in it, and `docker run` names `code`.
FROM debian:13-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*
COPY code/ /opt/code/
RUN ln -s /opt/code/code /usr/local/bin/code
LABEL org.opencontainers.image.source=https://github.com/codelovesme/code \
      org.opencontainers.image.description="The Code language" \
      org.opencontainers.image.licenses=LicenseRef-Code-Language-License
WORKDIR /work
CMD ["code", "--help"]
