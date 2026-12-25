# Tiny, deterministic build. The tag exists so Dependabot has a release stream to
# follow; the digest is what the build uses. The base is pinned by digest and pre-pulled, so the
# build does no network I/O; the single RUN layer keeps the work fixed across
# iterations.
FROM docker.io/library/alpine:3.25@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
RUN echo "benchmark build layer" > /benchmark-marker
