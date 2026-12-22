package encryption

import (
	hex "encoding/hex"
	errors "errors"
)

// UUID names one thing for good. It is random and never used again.
type UUID [ 16 ]byte

// ErrNotUUID is the answer for a text that is not a UUID.
var ErrNotUUID = errors.New( "not a UUID" )

// NewUUID draws a random UUID (version 4).
func NewUUID() ( id UUID ) {
	copy( id[ : ] , RandomBytes( len( id ) ) )
	id[ 6 ] = id[ 6 ] & 0x0f | 0x40
	id[ 8 ] = id[ 8 ] & 0x3f | 0x80
	return
}

func ( id UUID ) String() ( text string ) {
	digits := hex.EncodeToString( id[ : ] )
	text = digits[ :8 ] + "-" + digits[ 8:12 ] + "-" + digits[ 12:16 ] + "-" + digits[ 16:20 ] + "-" + digits[ 20: ]
	return
}

// ParseUUID reads the one way the host writes a UUID: lowercase, with its four
// dashes. Taking only that means two different texts are never the same thing.
func ParseUUID( text string ) ( id UUID , err error ) {
	err = ErrNotUUID
	if len( text ) != 36 { return }
	digits := text[ :8 ] + text[ 9:13 ] + text[ 14:18 ] + text[ 19:23 ] + text[ 24: ]
	raw , decode_err := hex.DecodeString( digits )
	if decode_err != nil { return }
	parsed := UUID( raw )
	if parsed.String() != text { return }
	id , err = parsed , nil
	return
}

// MarshalText and UnmarshalText make a UUID a text in JSON.
func ( id UUID ) MarshalText() ( text []byte , err error ) {
	text = []byte( id.String() )
	return
}

func ( id *UUID ) UnmarshalText( text []byte ) ( err error ) {
	*id , err = ParseUUID( string( text ) )
	return
}
