//go:build container

package config

// pinned is the fixed layout of the container image. Only docker/Dockerfile
// builds with the container tag. These are not settings, because they are the
// paths that docker/run.sh mounts into.
//
// The host listens on every address of the container, because Docker's
// published port arrives there from outside. What can be reached from outside
// the container is decided by docker.bind_address.
var pinned = layout{
	ConfigFile: "/app/config/config.yaml",
	DataDir:    "/app/data",
	ListenHost: "0.0.0.0",
}
