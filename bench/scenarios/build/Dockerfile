# Tiny, deterministic build. The tag exists so Dependabot has a release stream to
# follow; the digest is what the build uses. The base is pinned by digest and pre-pulled, so the
# build does no network I/O; the single RUN layer keeps the work fixed across
# iterations.
FROM docker.io/library/alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc
RUN echo "benchmark build layer" > /benchmark-marker
