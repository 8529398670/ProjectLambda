// Package wire is the one format in which anything talks to the host: a request
// that names a verb, and an envelope with the answer. It is the same over HTTP,
// inside the sealed connection and from a sandbox, so nothing here knows how a
// request travelled.
package wire

import (
	context "context"
	errors "errors"
	log "log"
	debug "runtime/debug"
	time "time"

	encryption "projectlambda/server/encryption"
)

// Dispatcher takes a request and gives back an envelope, whatever happens.
type Dispatcher struct {
	registry *Registry
	callers  Callers
	address  string
}

// NewDispatcher makes one for the host at address.
func NewDispatcher( registry *Registry , callers Callers , address string ) ( dispatcher *Dispatcher ) {
	dispatcher = &Dispatcher{ registry: registry , callers: callers , address: address }
	return
}

// Answer handles one request.
func ( dispatcher *Dispatcher ) Answer( ctx context.Context , sent Sent ) ( envelope Envelope ) {
	started := time.Now()
	request , failure := readRequest( sent )
	verb := dispatcher.registry.verbs[ request.verb ]
	if failure == nil {
		envelope = dispatcher.answer( ctx , sent , request , verb )
	} else {
		envelope = Failed( request.id , failure )
	}
	// A verb the host does not know is the caller's own text, so it is not
	// written down.
	name , code := "-" , ""
	if verb != nil { name = verb.Name }
	if envelope.Error != nil { code = " " + envelope.Error.Code }
	log.Printf( "[call] %s %s %d%s %s" , request.id , name , envelope.Status , code , time.Since( started ).Round( time.Millisecond / 10 ) )
	return
}

func ( dispatcher *Dispatcher ) answer( ctx context.Context , sent Sent , request request , verb *Verb ) ( envelope Envelope ) {
	defer func() {
		if cause := recover(); cause != nil {
			log.Printf( "[error] %s %s\n%s" , request.id , PanicText( cause ) , debug.Stack() )
			envelope = Failed( request.id , HostFailed() )
		}
	}()

	if !request.deadline.IsZero() {
		var cancel context.CancelFunc
		ctx , cancel = context.WithDeadline( ctx , request.deadline )
		defer cancel()
	}
	caller , failure := dispatcher.admit( ctx , sent , request , verb )
	if failure == nil && ctx.Err() != nil { failure = TimedOut( SourceHost ) }
	if failure != nil {
		envelope = Failed( request.id , failure )
		return
	}

	call := &Call{ RequestID: request.id , ActionID: request.action , Caller: caller }
	result , err := verb.run( ctx , call , request.input )
	envelope = Envelope{ Status: 200 , RequestID: request.id , Result: result }
	if err != nil { envelope = Failed( request.id , asFailure( request.id , err ) ) }
	return
}

// asFailure turns any error into one the caller may see.
func asFailure( id encryption.UUID , err error ) ( failure *Error ) {
	if errors.As( err , &failure ) { return }
	if errors.Is( err , context.DeadlineExceeded ) {
		failure = TimedOut( SourceHost )
		return
	}
	log.Printf( "[error] %s %v" , id , err )
	failure = HostFailed()
	return
}

// admit decides whether this request may use this verb, and as whom.
func ( dispatcher *Dispatcher ) admit( ctx context.Context , sent Sent , request request , verb *Verb ) ( caller *Caller , failure *Error ) {
	// Another site is refused first, whatever it asks for and with what. "null"
	// is another site too: it is what a locked page has.
	if sent.Origin != nil && *sent.Origin != dispatcher.address {
		failure = WrongOrigin()
		return
	}
	if verb == nil {
		failure = UnknownVerb()
		return
	}

	// A key beats a cookie: with one, the cookie is not looked at, so a page can
	// never reach a verb that is for the shell.
	if request.key != nil {
		caller , failure = dispatcher.callers.ByKey( ctx , *request.key )
		if failure == nil && caller.Kind & ( Page | Lambda ) & verb.For == 0 { failure = NotAllowed( "This key cannot use that verb." ) }
		return
	}

	if verb.For & ( Anyone | Session ) == 0 {
		failure = NotSignedIn()
		return
	}
	// A browser adds the cookie by itself, so it has to say where the request
	// came from.
	if sent.Origin == nil {
		failure = WrongOrigin()
		return
	}
	if verb.For & Anyone != 0 {
		caller = &Caller{ Kind: Anyone }
		return
	}
	caller , failure = dispatcher.callers.ByCookie( ctx , sent.Cookie )
	if failure == nil && verb.Changes && !dispatcher.callers.GoodCSRF( caller , request.csrf ) { failure = BadCSRF() }
	return
}
