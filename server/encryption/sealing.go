package encryption

import (
	cipher "crypto/cipher"
	binary "encoding/binary"
	errors "errors"

	chacha20poly1305 "golang.org/x/crypto/chacha20poly1305"
)

// ErrCannotOpen is the one answer for sealed bytes that do not open. Whether
// the key was wrong or the bytes were changed cannot be told apart.
var ErrCannotOpen = errors.New( "sealed bytes do not open" )

// Labels say what kind of thing is sealed, so one kind never opens as another.
const (
	labelRecord  = "record"
	labelDocBody = "doc.body"
	labelDocKey  = "doc.key"
)

// SealRecord seals a value of a database for one place in it. Moved to another
// bucket or key, it does not open. A bucket's name must not contain 0x00.
func SealRecord( key RecordKey , bucket string , place []byte , value []byte ) ( sealed []byte ) {
	sealed = seal( key.key , newNonce() , labelRecord , recordFields( bucket , place ) , value )
	return
}

func OpenRecord( key RecordKey , bucket string , place []byte , sealed []byte ) ( value []byte , err error ) {
	value , err = open( key.key , labelRecord , recordFields( bucket , place ) , sealed )
	return
}

func NewDocKey() ( key DocKey ) {
	key = DocKey{ Key( RandomBytes( KeySize ) ) }
	return
}

// SealBody seals a doc's body for one revision of one doc.
func SealBody( key DocKey , doc UUID , revision uint64 , body []byte ) ( sealed []byte ) {
	sealed = seal( key.key , newNonce() , labelDocBody , bodyFields( doc , revision ) , body )
	return
}

func OpenBody( key DocKey , doc UUID , revision uint64 , sealed []byte ) ( body []byte , err error ) {
	body , err = open( key.key , labelDocBody , bodyFields( doc , revision ) , sealed )
	return
}

// WrapDocKey seals a doc's key, so that the host can open that doc.
func WrapDocKey( key WrapKey , doc UUID , doc_key DocKey ) ( wrapped []byte ) {
	wrapped = seal( key.key , newNonce() , labelDocKey , doc[ : ] , doc_key.key[ : ] )
	return
}

func UnwrapDocKey( key WrapKey , doc UUID , wrapped []byte ) ( doc_key DocKey , err error ) {
	raw , err := open( key.key , labelDocKey , doc[ : ] , wrapped )
	if err != nil { return }
	if len( raw ) != KeySize {
		err = ErrCannotOpen
		return
	}
	doc_key = DocKey{ Key( raw ) }
	return
}

func recordFields( bucket string , place []byte ) ( fields []byte ) {
	fields = append( append( []byte( bucket ) , 0 ) , place... )
	return
}

func bodyFields( doc UUID , revision uint64 ) ( fields []byte ) {
	fields = binary.BigEndian.AppendUint64( append( []byte{} , doc[ : ]... ) , revision )
	return
}

func newNonce() ( nonce []byte ) {
	// 24 random bytes are so many that two are never the same by chance.
	nonce = RandomBytes( chacha20poly1305.NonceSizeX )
	return
}

// associated is what a sealed value is tied to: label, 0x00, algorithm ID and
// the fields.
func associated( label string , algorithm byte , fields []byte ) ( data []byte ) {
	data = append( append( []byte( label ) , 0 , algorithm ) , fields... )
	return
}

// seal takes the nonce only so that the known answers can be tested. Everything
// else passes newNonce().
func seal( key Key , nonce []byte , label string , fields []byte , value []byte ) ( sealed []byte ) {
	sealed = make( []byte , 0 , 1 + len( nonce ) + len( value ) + chacha20poly1305.Overhead )
	sealed = append( append( sealed , algorithmXChaCha ) , nonce... )
	sealed = newXChaCha( key ).Seal( sealed , nonce , value , associated( label , algorithmXChaCha , fields ) )
	return
}

func open( key Key , label string , fields []byte , sealed []byte ) ( value []byte , err error ) {
	err = ErrCannotOpen
	const start = 1 + chacha20poly1305.NonceSizeX
	if len( sealed ) < start + chacha20poly1305.Overhead || sealed[ 0 ] != algorithmXChaCha { return }
	opened , open_err := newXChaCha( key ).Open( []byte{} , sealed[ 1:start ] , sealed[ start: ] , associated( label , algorithmXChaCha , fields ) )
	if open_err != nil { return }
	value , err = opened , nil
	return
}

func newXChaCha( key Key ) ( result cipher.AEAD ) {
	result , err := chacha20poly1305.NewX( key[ : ] )
	// It fails only for a key of another size.
	if err != nil { panic( err ) }
	return
}
