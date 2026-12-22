package config

import (
	errors "errors"
	fmt "fmt"
	io "io"
	fs "io/fs"
	os "os"
	filepath "path/filepath"
	strconv "strconv"
	strings "strings"
)

// Usage lists what RunCommand takes.
const Usage = `  host config init [address]   make config.yaml and secret.key where they are missing
  host config check            check config.yaml
  host config shell            print the settings for the scripts in docker/
`

// RunCommand is `host config ...`. example is the text of config.example.yaml.
func RunCommand( arguments []string , example []byte , out io.Writer ) ( err error ) {
	command := ""
	if len( arguments ) > 0 { command = arguments[ 0 ] }
	switch {
	case command == "init" && len( arguments ) <= 2:
		address := ""
		if len( arguments ) == 2 { address = arguments[ 1 ] }
		err = initialize( pinned.ConfigFile , address , example , out )
	case command == "check" && len( arguments ) == 1:
		err = check( out )
	case command == "shell" && len( arguments ) == 1:
		err = shell( out )
	default:
		err = errors.New( "usage:\n" + Usage )
	}
	return
}

// initialize makes the files that are missing and leaves the others alone.
func initialize( path string , address string , example []byte , out io.Writer ) ( err error ) {
	path , err = filepath.Abs( path )
	if err != nil { return }
	content := example
	if address != "" {
		content = []byte( strings.Replace( string( example ) , `address: ""` , "address: " + strconv.Quote( address ) , 1 ) )
	}
	root := filepath.Dir( filepath.Dir( path ) )
	if address != "" {
		if _ , _ , problems := parse( content , root ); len( problems ) > 0 {
			err = errors.New( problems[ 0 ].Message )
			return
		}
	}
	err = os.MkdirAll( filepath.Dir( path ) , 0o755 )
	if err != nil { return }
	err = writeNew( path , content )
	switch {
	case err == nil:
		fmt.Fprintf( out , "Made %s\n" , path )
	case errors.Is( err , fs.ErrExist ):
		fmt.Fprintf( out , "Kept %s\n" , path )
		err = nil
	default:
		return
	}

	// The data folder decides whether a new key is safe to make. Without an
	// address the file does not pass its checks yet, so that is read leniently.
	raw , err := os.ReadFile( path )
	if err != nil { return }
	settings , _ , _ := parse( raw , root )
	if settings == nil {
		err = fmt.Errorf( "%s is not valid YAML, so secret.key was not made" , path )
		return
	}
	settings.SecretFile = filepath.Join( filepath.Dir( path ) , "secret.key" )
	_ , created , err := LoadSecret( settings )
	if err != nil { return }
	word := "Kept"
	if created { word = "Made" }
	fmt.Fprintf( out , "%s %s\n" , word , settings.SecretFile )
	return
}

func check( out io.Writer ) ( err error ) {
	settings , warnings , err := Load()
	if err != nil { return }
	for _ , warning := range warnings { fmt.Fprintf( out , "warning: %s: %s\n" , settings.File , warning ) }
	fmt.Fprintf( out , "%s is fine\n" , settings.File )
	return
}

// shell prints the settings as shell assignments, so that no script has to read
// YAML.
func shell( out io.Writer ) ( err error ) {
	settings , _ , err := Load()
	if err != nil { return }
	for _ , pair := range [][ 2 ]string{
		{ "address" , settings.Address },
		{ "port" , strconv.Itoa( settings.Port ) },
		{ "config_file" , settings.File },
		{ "secret_file" , settings.SecretFile },
		{ "data_dir" , settings.DataDir },
		{ "docker_bind_address" , settings.Docker.BindAddress },
		{ "docker_network" , settings.Docker.Network },
		{ "docker_subnet" , settings.Docker.Subnet },
		{ "docker_gateway" , settings.Docker.Gateway },
		{ "docker_memory" , strconv.FormatInt( settings.Docker.Memory , 10 ) },
		{ "docker_cpus" , settings.Docker.CPUs },
		{ "docker_pids" , strconv.Itoa( settings.Docker.PIDs ) },
	} {
		fmt.Fprintf( out , "%s=%s\n" , pair[ 0 ] , quote( pair[ 1 ] ) )
	}
	return
}

// quote makes a value safe to eval in a shell, whatever is in it.
func quote( value string ) ( result string ) {
	result = "'" + strings.ReplaceAll( value , "'" , `'\''` ) + "'"
	return
}
