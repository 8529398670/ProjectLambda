package wire

import (
	fmt "fmt"
	time "time"
)

// Error is an error as the caller sees it. Its message is one plain sentence
// for a person, and never holds a path, a secret or anything from inside.
type Error struct {
	Status     int            `json:"-"`
	Code       string         `json:"code"`
	Message    string         `json:"message"`
	Source     string         `json:"source"`
	Details    map[string]any `json:"details,omitempty"`
	RetryAfter int            `json:"retry_after,omitempty"`
}

const (
	SourceHost   = "host"
	SourceLambda = "lambda"
)

func ( failure *Error ) Error() ( text string ) {
	text = failure.Code + ": " + failure.Message
	return
}

func hostError( status int , code string , message string , details map[string]any ) ( failure *Error ) {
	failure = &Error{ Status: status , Code: code , Message: message , Source: SourceHost , Details: details }
	return
}

// BadRequest is for something that is not a valid request at all.
func BadRequest( message string ) ( failure *Error ) {
	failure = hostError( 400 , "bad_request" , message , nil )
	return
}

// BadInput is for a field that a verb refuses.
func BadInput( field string , message string ) ( failure *Error ) {
	failure = hostError( 400 , "bad_input" , message , map[string]any{ "field": field } )
	return
}

func NotSupported( message string ) ( failure *Error ) {
	failure = hostError( 400 , "not_supported" , message , nil )
	return
}

func NotSignedIn() ( failure *Error ) {
	failure = hostError( 401 , "not_signed_in" , "You are not signed in." , nil )
	return
}

// KeyExpired is the one answer for a key that is unknown, ended or expired.
func KeyExpired() ( failure *Error ) {
	failure = hostError( 401 , "key_expired" , "The key has ended." , nil )
	return
}

func NotAllowed( message string ) ( failure *Error ) {
	failure = hostError( 403 , "not_allowed" , message , nil )
	return
}

func WrongOrigin() ( failure *Error ) {
	failure = hostError( 403 , "wrong_origin" , "The request came from another site." , nil )
	return
}

func BadCSRF() ( failure *Error ) {
	failure = hostError( 403 , "bad_csrf" , "The page is out of date. Load it again." , nil )
	return
}

func NotFound( message string ) ( failure *Error ) {
	failure = hostError( 404 , "not_found" , message , nil )
	return
}

func UnknownVerb() ( failure *Error ) {
	failure = hostError( 404 , "unknown_verb" , "The host has no such verb." , nil )
	return
}

func NotPost() ( failure *Error ) {
	failure = hostError( 405 , "not_post" , "This address takes only POST." , nil )
	return
}

// TooBig gives the limit and, if it is known, the size that was sent.
func TooBig( limit int64 , size int64 ) ( failure *Error ) {
	details := map[string]any{ "limit": limit }
	if size > 0 { details[ "size" ] = size }
	failure = hostError( 413 , "too_big" , "That is larger than the host takes." , details )
	return
}

// TooManyRequests says when to try again, rounded up to whole seconds.
func TooManyRequests( wait time.Duration ) ( failure *Error ) {
	failure = hostError( 429 , "too_many_requests" , "Too many requests. Wait a moment." , nil )
	failure.RetryAfter = max( int( ( wait + time.Second - 1 ) / time.Second ) , 1 )
	return
}

// HostFailed says nothing about what went wrong. The log does.
func HostFailed() ( failure *Error ) {
	failure = hostError( 500 , "host_failed" , "Something went wrong in the host." , nil )
	return
}

func TimedOut( source string ) ( failure *Error ) {
	failure = hostError( 500 , "timed_out" , "It took too long." , nil )
	failure.Source = source
	return
}

// PanicText describes a panic for the log. A panic can carry any value, a
// caller's text included, so only what Go itself says is written out.
func PanicText( cause any ) ( text string ) {
	text = fmt.Sprintf( "panic with a %T" , cause )
	if known , is_runtime := cause.( interface{ RuntimeError() } ); is_runtime { text = fmt.Sprintf( "panic: %v" , known ) }
	return
}
