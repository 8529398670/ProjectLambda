// Command host is ProjectLambda's host. This file only reads the command and
// wires the parts together. Everything of substance is under server/.
package main

import (
	context "context"
	_ "embed"
	errors "errors"
	fmt "fmt"
	io "io"
	log "log"
	os "os"
	signal "os/signal"
	syscall "syscall"

	config "projectlambda/server/config"
	encryption "projectlambda/server/encryption"
	store "projectlambda/server/store"
	web "projectlambda/server/web"
	wire "projectlambda/server/wire"
)

//go:embed config/config.example.yaml
var exampleSettings []byte

// Set by the scripts that build the host.
var commit = "unknown"

func main() {
	err := run( os.Args[ 1: ] )
	if err != nil {
		fmt.Fprintf( os.Stderr , "error: %v\n" , err )
		os.Exit( 1 )
	}
}

func run( arguments []string ) ( err error ) {
	command := ""
	if len( arguments ) > 0 { command = arguments[ 0 ] }
	if command == "config" {
		err = config.RunCommand( arguments[ 1: ] , exampleSettings , os.Stdout )
		return
	}
	if len( arguments ) > 1 {
		err = fmt.Errorf( "%s takes nothing after it" , command )
		return
	}
	switch command {
	case "serve":
		err = serve()
	case "health":
		err = health()
	case "version":
		fmt.Println( commit )
	case "help" , "-h" , "--help":
		usage( os.Stdout )
	default:
		// A mistyped command must not start the host by accident.
		usage( os.Stderr )
		err = errors.New( "there is no such command" )
	}
	return
}

func usage( out io.Writer ) {
	fmt.Fprint( out , "Usage:\n  host serve                   run the host\n  host health                  check that the host on this machine is up\n" , config.Usage , "  host version                 print the commit it was built from\n" )
}

func health() ( err error ) {
	settings , _ , err := config.Load()
	if err != nil { return }
	err = web.CheckHealth( settings.Port )
	return
}

func serve() ( err error ) {
	settings , warnings , err := config.Load()
	if err != nil { return }
	for _ , warning := range warnings { log.Printf( "[config] warning: %s" , warning ) }

	secret , created , err := config.LoadSecret( settings )
	if err != nil { return }
	if created { log.Printf( "[secret] made %s. Back it up: nothing else can open the data" , settings.SecretFile ) }

	database , err := store.OpenHost( settings.DataDir , encryption.NewHostKeys( secret ) )
	if err != nil { return }
	defer func() { err = errors.Join( err , database.Close() ) }()

	// The first signal stops the host cleanly. A second one stops it at once.
	ctx , stop := signal.NotifyContext( context.Background() , os.Interrupt , syscall.SIGTERM )
	defer stop()
	forget := context.AfterFunc( ctx , func() {
		log.Printf( "[stop] finishing open requests" )
		stop()
	} )
	// So that a start that fails does not log a stop.
	defer forget()

	log.Printf( "[start] %s, port %d, commit %s" , settings.Address , settings.Port , commit )
	err = web.New( settings , wire.NewDispatcher( verbs( settings ) , wire.Nobody{} , settings.Address ) ).Serve( ctx )
	if err == nil { log.Printf( "[stop] stopped" ) }
	return
}

// verbs is everything this host can be asked to do.
func verbs( settings *config.Settings ) ( registry *wire.Registry ) {
	registry = wire.NewRegistry()
	wire.RegisterDescribe( registry , wire.Limits{ Doc: settings.DocSize , Call: settings.CallSize , Batch: settings.BatchSize } )
	return
}
