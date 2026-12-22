package wire

import (
	json "encoding/json"
	regexp "regexp"
	time "time"

	encryption "projectlambda/server/encryption"
)

// Sent is a request as it arrived, with what the way it came says about it. The
// dispatcher knows nothing else about HTTP.
type Sent struct {
	Body []byte
	// Bearer is the key from an Authorization header, or nil.
	Bearer *string
	// Cookie is the sign-in cookie, or "".
	Cookie string
	// Origin is what the browser says about where it came from, or nil.
	Origin *string
	// Idempotency is whether there was an Idempotency-Key header.
	Idempotency bool
}

type request struct {
	verb     string
	input    json.RawMessage
	key      *string
	csrf     string
	id       encryption.UUID
	action   encryption.UUID
	deadline time.Time
}

var verbName = regexp.MustCompile( `^[a-z][a-z_]*\.[a-z][a-z_]*$` )

// readRequest checks everything about a request that does not depend on its
// verb. id is always one to answer with: the caller's if it could be read.
func readRequest( sent Sent ) ( result request , failure *Error ) {
	result.id = encryption.NewUUID()
	if problem := CheckJSON( sent.Body ); problem != "" {
		failure = BadRequest( problem )
		return
	}
	// By hand and not into a struct, because Go would also take "Verb".
	fields := map[string]json.RawMessage{}
	if err := json.Unmarshal( sent.Body , &fields ); err != nil || fields == nil {
		failure = BadRequest( "The request is not one valid JSON object." )
		return
	}

	id , id_failure := readID( fields , "request_id" , result.id )
	if id_failure != nil {
		failure = id_failure
		return
	}
	result.id = id

	if _ , found := fields[ "idempotency_key" ]; found || sent.Idempotency {
		failure = NotSupported( "The host does not support idempotency keys yet." )
		return
	}
	result.action , failure = readID( fields , "action_id" , encryption.NewUUID() )
	if failure != nil { return }

	verb , failure := readText( fields , "verb" )
	if failure != nil { return }
	if verb == nil || !verbName.MatchString( *verb ) {
		failure = BadRequest( "verb must be a name such as docs.get." )
		return
	}
	result.verb = *verb

	result.key , failure = readText( fields , "key" )
	if failure != nil { return }
	if sent.Bearer != nil {
		if result.key != nil && *result.key != *sent.Bearer {
			failure = BadRequest( "The request has two different keys." )
			return
		}
		result.key = sent.Bearer
	}

	csrf , failure := readText( fields , "csrf" )
	if failure != nil { return }
	if csrf != nil { result.csrf = *csrf }

	deadline , failure := readText( fields , "deadline" )
	if failure != nil { return }
	if deadline != nil {
		moment , err := time.Parse( time.RFC3339 , *deadline )
		if _ , offset := moment.Zone(); err != nil || offset != 0 {
			failure = BadRequest( "deadline must be a time in UTC such as 2026-12-22T17:00:30Z." )
			return
		}
		result.deadline = moment
	}

	result.input = json.RawMessage( "{}" )
	if input , found := fields[ "input" ]; found && string( input ) != "null" {
		if input[ 0 ] != '{' {
			failure = BadRequest( "input must be an object." )
			return
		}
		result.input = input
	}
	return
}

// readText reads an optional text. A null is the same as leaving it out.
func readText( fields map[string]json.RawMessage , name string ) ( value *string , failure *Error ) {
	raw , found := fields[ name ]
	if !found { return }
	if err := json.Unmarshal( raw , &value ); err != nil {
		value = nil
		failure = BadRequest( name + " must be a text." )
	}
	return
}

func readID( fields map[string]json.RawMessage , name string , fallback encryption.UUID ) ( id encryption.UUID , failure *Error ) {
	id = fallback
	text , failure := readText( fields , name )
	if failure != nil || text == nil { return }
	parsed , err := encryption.ParseUUID( *text )
	if err != nil {
		failure = BadRequest( name + " must be a UUID in lowercase." )
		return
	}
	id = parsed
	return
}
