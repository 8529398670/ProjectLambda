package encryption

import (
	fmt "fmt"

	blake2b "golang.org/x/crypto/blake2b"
)

// Key is any secret key.
type Key [ KeySize ]byte

// No key ever shows itself in a log, whatever holds it. Each type needs its own
// Format, because fmt does not call the one of a private field.
func ( Key ) Format( state fmt.State , _ rune )         { hide( state ) }
func ( RecordKey ) Format( state fmt.State , _ rune )   { hide( state ) }
func ( DocIDKey ) Format( state fmt.State , _ rune )    { hide( state ) }
func ( WrapKey ) Format( state fmt.State , _ rune )     { hide( state ) }
func ( PageFileKey ) Format( state fmt.State , _ rune ) { hide( state ) }
func ( CSRFKey ) Format( state fmt.State , _ rune )     { hide( state ) }
func ( DocKey ) Format( state fmt.State , _ rune )      { hide( state ) }
func ( HostKeys ) Format( state fmt.State , _ rune )    { hide( state ) }

func hide( state fmt.State ) { fmt.Fprint( state , "[key]" ) }

// Each kind of key has a type of its own, so one cannot be handed to a function
// that wants another.
type (
	// RecordKey seals the records of one database.
	RecordKey struct{ key Key }
	// DocIDKey hides the IDs of docs in an instance's index.
	DocIDKey struct{ key Key }
	// WrapKey wraps the keys of an instance's docs.
	WrapKey struct{ key Key }
	// PageFileKey signs the addresses of page files.
	PageFileKey struct{ key Key }
	// CSRFKey makes CSRF tokens.
	CSRFKey struct{ key Key }
	// DocKey seals the body of one doc.
	DocKey struct{ key Key }
)

// HostKeys are the keys made from secret.key. Nothing is sealed with secret.key
// itself.
type HostKeys struct {
	Records   RecordKey
	PageFiles PageFileKey
	CSRF      CSRFKey
	secret    Key
}

// InstanceKeys are the keys of one instance. They open nothing of another.
type InstanceKeys struct {
	Records RecordKey
	DocIDs  DocIDKey
	DocKeys WrapKey
}

func NewHostKeys( secret Key ) ( keys HostKeys ) {
	keys = HostKeys{
		Records:   RecordKey{ subkey( secret , "host.records" ) },
		PageFiles: PageFileKey{ subkey( secret , "host.page-files" ) },
		CSRF:      CSRFKey{ subkey( secret , "host.csrf" ) },
		secret:    secret,
	}
	return
}

// Instance makes the keys of one instance.
func ( keys HostKeys ) Instance( id UUID ) ( result InstanceKeys ) {
	root := instanceRoot( keys.secret , id )
	result = InstanceKeys{
		Records: RecordKey{ subkey( root , "records" ) },
		DocIDs:  DocIDKey{ subkey( root , "doc-ids" ) },
		DocKeys: WrapKey{ subkey( root , "doc-keys" ) },
	}
	return
}

func instanceRoot( secret Key , id UUID ) ( root Key ) {
	root = subkey( secret , "instance" , id[ : ]... )
	return
}

// subkey is BLAKE2b keyed with the parent over a label, and over 0x00 and a
// UUID when the key belongs to one thing.
func subkey( parent Key , label string , owner ...byte ) ( result Key ) {
	message := []byte( label )
	if len( owner ) > 0 { message = append( append( message , 0 ) , owner... ) }
	result = Key( keyedHash( parent , message ) )
	return
}

func keyedHash( key Key , message []byte ) ( sum []byte ) {
	hash , err := blake2b.New256( key[ : ] )
	// It fails only for a key of more than 64 bytes, and a Key has 32.
	if err != nil { panic( err ) }
	hash.Write( message )
	sum = hash.Sum( nil )
	return
}
