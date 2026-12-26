#!/bin/bash
S=$(cd "$(dirname "$0")" && pwd); export DOCKER_CONFIG=$S/dockercfg DOCKER_HOST=unix://$S/apphome/docker.sock BUILDX_CONFIG=$S/dockercfg/buildx; exec docker "$@"
