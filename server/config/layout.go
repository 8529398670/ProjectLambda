package config

// layout is what differs between a container and any other machine. An empty
// DataDir means the settings decide.
type layout struct {
	ConfigFile string
	DataDir    string
	ListenHost string
}
