# The parts of the runner that are not built here, with where they come from. It is
# sourced from the project's own folder.
#
# Old kernels disappear from their address after about two months, so docker/run.sh
# keeps the checked files. A new one needs a new sum, and every test of
# scripts/test.sh sandbox.

firecracker_file=firecracker-v1.19.0-x86_64.tgz
firecracker_url=https://github.com/firecracker-microvm/firecracker/releases/download/v1.19.0/$firecracker_file
firecracker_sha256=400ed33374acad0ab938d0462bfcc4b86a972ea0ae36c8caaab2cf9dc9df5d4a

kernel_file=vmlinux-6.18.65
kernel_url=https://s3.amazonaws.com/spec.ccfc.min/firecracker-ci/20261223-b7cee793f541-0/x86_64/$kernel_file
kernel_sha256=bb7efee17a28f5b360fc7e60f25e5cc74b0cf12106e6aee05e9b6193b9028569
