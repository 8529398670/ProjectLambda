//go:build !container

package config

// pinned is where things are outside a container: the settings in the folder
// the command runs in, the data where the settings say, and only this machine
// can reach the port.
var pinned = layout{
	ConfigFile: "config/config.yaml",
	ListenHost: "127.0.0.1",
}
