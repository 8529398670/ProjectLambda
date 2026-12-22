package wire

import (
	context "context"
	json "encoding/json"
	reflect "reflect"
	slices "slices"

	encryption "projectlambda/server/encryption"
)

// Kind is a kind of caller. A verb names all the kinds that may use it.
type Kind uint8

const (
	// Anyone is someone who shows no key. Only links.* is for them.
	Anyone Kind = 1 << iota
	// Session is the shell, with the sign-in cookie.
	Session
	// Page is an app's page, with the key the shell added.
	Page
	// Lambda is a running lambda, with its call key.
	Lambda
)

// Caller is who sent a request, once that is proven.
type Caller struct {
	Kind Kind
}

// Callers knows the keys and cookies the host has given out.
type Callers interface {
	// ByKey finds a page or lambda. The failure is KeyExpired for any key that
	// is not good, whatever is wrong with it.
	ByKey( ctx context.Context , key string ) ( caller *Caller , failure *Error )
	// ByCookie finds a session. The failure is NotSignedIn if there is none.
	ByCookie( ctx context.Context , cookie string ) ( caller *Caller , failure *Error )
	// GoodCSRF is whether the token belongs to the session.
	GoodCSRF( caller *Caller , token string ) bool
}

// Nobody is a Callers that has given out nothing.
type Nobody struct{}

func ( Nobody ) ByKey( context.Context , string ) ( caller *Caller , failure *Error ) {
	failure = KeyExpired()
	return
}

func ( Nobody ) ByCookie( context.Context , string ) ( caller *Caller , failure *Error ) {
	failure = NotSignedIn()
	return
}

func ( Nobody ) GoodCSRF( *Caller , string ) ( result bool ) { return }

// Call is one use of a verb.
type Call struct {
	RequestID encryption.UUID
	// ActionID is saved with every change the call makes.
	ActionID encryption.UUID
	Caller   *Caller
}

// Verb is what the registry knows about one verb.
type Verb struct {
	Name string
	// For is every kind of caller that may use it.
	For Kind
	// Changes is whether it changes something. With a cookie, it then needs a
	// CSRF token.
	Changes bool

	run func( ctx context.Context , call *Call , input json.RawMessage ) ( result json.RawMessage , err error )
}

// Registry holds every verb. It is filled at the start and only read after.
type Registry struct {
	verbs map[string]*Verb
}

func NewRegistry() ( registry *Registry ) {
	registry = &Registry{ verbs: map[string]*Verb{} }
	return
}

// Register adds a verb. In is a struct with input tags (see readInput). An
// error that is not an *Error reaches the log only, and the caller gets
// host_failed.
func Register[ In any , Out any ]( registry *Registry , verb Verb , do func( ctx context.Context , call *Call , input In ) ( Out , error ) ) {
	if !verbName.MatchString( verb.Name ) || verb.For == 0 || registry.verbs[ verb.Name ] != nil { panic( "wire: cannot register " + verb.Name ) }
	checkInputType( reflect.TypeFor[ In ]() )
	verb.run = func( ctx context.Context , call *Call , raw json.RawMessage ) ( result json.RawMessage , err error ) {
		var input In
		if failure := readInput( raw , &input ); failure != nil {
			err = failure
			return
		}
		out , err := do( ctx , call , input )
		if err != nil { return }
		result , err = encode( out )
		return
	}
	registry.verbs[ verb.Name ] = &verb
}

// Names lists the verbs one kind of caller may use.
func ( registry *Registry ) Names( kind Kind ) ( names []string ) {
	names = []string{}
	for name , verb := range registry.verbs {
		if verb.For & kind != 0 { names = append( names , name ) }
	}
	slices.Sort( names )
	return
}
