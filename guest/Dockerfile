# syntax=docker/dockerfile:1
# Guest artifacts: `Image` (raw arm64 kernel) and `rootfs.erofs`.
#   docker build --output type=local,dest=out guest
#
# The kernel is libkrun's Linux tree: it carries the VIRTIO_FS_F_SYNC driver patches that let
# virtio-fs requests complete on the vCPU thread. Kernel and patches are GPL-2.0.
ARG KERNEL_TAG=v6.1.1-7.3.8
ARG LIBKRUNFW_REV=01b998d40d69b9386093a3d11bd75d19a988c463
ARG FEX_TAG=FEX-2612.1
ARG CRUN_VERSION=1.32

FROM debian:trixie-slim AS kernel
ARG KERNEL_TAG LIBKRUNFW_REV
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
      build-essential bc bison flex libelf-dev libssl-dev git ca-certificates python3 curl kmod
RUN git clone -q --depth 1 --branch "$KERNEL_TAG" https://github.com/libkrun/linux.git /src
WORKDIR /src
RUN curl -fsSL -o /tmp/base "https://raw.githubusercontent.com/libkrun/libkrunfw/$LIBKRUNFW_REV/config-libkrunfw_aarch64"
COPY kernel.patch /tmp/
RUN patch -p1 < /tmp/kernel.patch
COPY kernel.config /tmp/fragment
# Objects live in a cache mount, so changing one option recompiles only what depends on it.
#
# The flags keep call chains short. Apple's processors predict about 49 nested returns. With more
# than that, every return on the way back is mispredicted, and a network packet went that deep.
RUN --mount=type=cache,target=/build,id=coble-kernel-o3 \
    scripts/kconfig/merge_config.sh -O /build -m /tmp/base /tmp/fragment >/dev/null \
 && make -s O=/build olddefconfig \
 && echo "Options the kernel did not accept:" && ! grep '=[^n]' /tmp/fragment | grep -vxFf /build/.config \
 && make -s O=/build KCFLAGS="-O3 -foptimize-sibling-calls" -j"$(nproc)" Image modules \
 && make -s O=/build INSTALL_MOD_PATH=/mods INSTALL_MOD_STRIP=1 modules_install \
 && rm -f /mods/lib/modules/*/build \
 && cp /build/arch/arm64/boot/Image /Image && cp /build/.config /kernel.config

# Runs programs for amd64: translates them, with the memory order of x86 done by the processor.
FROM debian:trixie-slim AS fex
ARG FEX_TAG
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
      ca-certificates git g++ clang lld llvm cmake ninja-build pkg-config python3
RUN git clone -q --depth 1 --branch "$FEX_TAG" --recurse-submodules --shallow-submodules \
      https://github.com/FEX-Emu/FEX /src
WORKDIR /src
COPY fex.patch /tmp/
RUN git apply /tmp/fex.patch \
 && cmake -B /build -G Ninja -Wno-dev -DCMAKE_BUILD_TYPE=Release -DTUNE_CPU=apple-m1 \
      -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ -DUSE_LINKER=lld \
      -DCMAKE_EXE_LINKER_FLAGS=-static-pie -DCMAKE_CXX_SCAN_FOR_MODULES=OFF -DENABLE_CCACHE=OFF \
      -DBUILD_FEXCONFIG=OFF -DBUILD_TESTING=OFF -DENABLE_OFFLINE_TELEMETRY=OFF >/dev/null \
 && ninja -C /build FEX | tail -n 1 \
 && ! readelf -lW /build/Bin/FEX | grep INTERP

# Starts containers. It does what runc does, in C instead of Go: 12 ms less for `docker exec`, 19 for `docker run`.
FROM alpine:3.25 AS crun
ARG CRUN_VERSION
RUN apk add --no-cache build-base python3 argp-standalone linux-headers json-c-dev libcap-dev libcap-static \
      libseccomp-dev libseccomp-static
ADD --checksum=sha256:7ee9404fddd0def1ad6d2e9de9db0e0afb998a14919d9320447122611386b2bb \
      https://github.com/containers/crun/releases/download/$CRUN_VERSION/crun-$CRUN_VERSION.tar.gz /src.tar.gz
WORKDIR /src
COPY crun.patch /tmp/
RUN tar xzf /src.tar.gz --strip-components=1 && patch -p1 < /tmp/crun.patch \
 && ./configure --quiet --disable-systemd --disable-shared --enable-static LDFLAGS=-static-libgcc \
 && make -s -j"$(nproc)" LDFLAGS=-all-static >/dev/null && strip crun && ! readelf -lW crun | grep INTERP && ./crun --version

FROM alpine:3.25 AS rootfs
RUN apk add --no-cache docker-engine containerd nftables iptables e2fsprogs ca-certificates \
      qemu-x86_64 util-linux-misc git openssh-client-default
# Mount points must exist: the image is read-only.
RUN mkdir -p /Users /Volumes /private /data /lower && rm -rf /var/cache/apk/* /lib/apk/db/lock
# What Docker never asks for: Kubernetes' interface, other file systems' snapshots, tracing.
RUN sed -i 's/^disabled_plugins = .*/disabled_plugins = [ \
      "io.containerd.cri.v1.images", "io.containerd.cri.v1.runtime", "io.containerd.grpc.v1.cri", \
      "io.containerd.podsandbox.controller.v1.podsandbox", "io.containerd.nri.v1.nri", \
      "io.containerd.sandbox.controller.v1.shim", "io.containerd.tracing.processor.v1.otlp", \
      "io.containerd.internal.v1.tracing", "io.containerd.internal.v1.opt", \
      "io.containerd.snapshotter.v1.btrfs", "io.containerd.snapshotter.v1.devmapper", \
      "io.containerd.snapshotter.v1.zfs", "io.containerd.snapshotter.v1.blockfile", \
      "io.containerd.snapshotter.v1.erofs" ]/' /etc/containerd/config.toml \
 && grep -q '^disabled_plugins = .*erofs' /etc/containerd/config.toml
# The translator of a setuid program runs as root, so it must not take orders from whoever starts the program.
# QEMU takes them from variables like QEMU_LOG_FILENAME. No variable can have a = in its name.
RUN sed -i 's/QEMU_/QEMU=/g' /usr/bin/qemu-x86_64 && ! grep -q QEMU_ /usr/bin/qemu-x86_64
COPY --from=kernel /mods/lib/modules /lib/modules
# Under runc's name, because Docker's builder knows no other.
COPY --from=crun /src/crun /usr/bin/runc
COPY --from=crun /src/COPYING /src/COPYING.libcrun /usr/share/licenses/crun/
COPY --from=fex /build/Bin/FEX /usr/bin/
COPY --from=fex /src/LICENSE /usr/share/licenses/FEX

FROM alpine:3.25 AS pack
RUN apk add --no-cache erofs-utils
COPY --from=rootfs / /rootfs
RUN mkfs.erofs --quiet -zlz4 -C16384 -T0 --all-root /rootfs.erofs /rootfs

FROM scratch
COPY --from=kernel /Image /kernel.config /
COPY --from=pack /rootfs.erofs /
