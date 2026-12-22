package wire

import (
	bytes "bytes"
	json "encoding/json"

	encryption "projectlambda/server/encryption"
)

// Envelope is every answer: a status, the request's ID, and exactly one of
// result, job and error.
type Envelope struct {
	Status    int              `json:"status"`
	RequestID encryption.UUID  `json:"request_id"`
	Result    json.RawMessage  `json:"result,omitempty"` // "null" is a result too
	Job       *encryption.UUID `json:"job,omitempty"`
	Error     *Error           `json:"error,omitempty"`
}

// Failed makes the envelope of an error.
func Failed( id encryption.UUID , failure *Error ) ( envelope Envelope ) {
	envelope = Envelope{ Status: failure.Status , RequestID: id , Error: failure }
	return
}

// JSON writes the envelope.
func ( envelope Envelope ) JSON() ( text []byte ) {
	text , err := encode( envelope )
	if err != nil {
		// Only details that cannot be written as JSON get here.
		text , _ = encode( Failed( envelope.RequestID , HostFailed() ) )
	}
	return
}

// encode writes JSON with < > and & as they are, so a doc comes back in the
// characters it was sent in.
func encode( value any ) ( text []byte , err error ) {
	buffer := bytes.Buffer{}
	encoder := json.NewEncoder( &buffer )
	encoder.SetEscapeHTML( false )
	err = encoder.Encode( value )
	text = bytes.TrimSuffix( buffer.Bytes() , []byte( "\n" ) )
	return
}
