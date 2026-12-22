package encryption

import (
	bytes "bytes"
	hex "encoding/hex"
	json "encoding/json"
	fmt "fmt"
	os "os"
	regexp "regexp"
	strings "strings"
	testing "testing"
)

type hexBytes []byte

func ( value *hexBytes ) UnmarshalText( text []byte ) ( err error ) {
	*value , err = hex.DecodeString( string( text ) )
	return
}

type vectors struct {
	SecretKey     hexBytes `json:"secret_key"`
	Instance      hexBytes `json:"instance"`
	Doc           hexBytes `json:"doc"`
	DocKey        hexBytes `json:"doc_key"`
	Nonce         hexBytes `json:"nonce"`
	Revision      uint64   `json:"revision"`
	Body          string   `json:"body"`
	HostRecords   hexBytes `json:"host_records"`
	InstanceRoot  hexBytes `json:"instance_root"`
	DocKeys       hexBytes `json:"doc_keys"`
	WrappedDocKey hexBytes `json:"wrapped_doc_key"`
	SealedBody    hexBytes `json:"sealed_body"`
}

func TestKnownAnswers( t *testing.T ) {
	raw , err := os.ReadFile( "testdata/vectors.json" )
	if err != nil { t.Fatal( err ) }
	known := vectors{}
	if err = json.Unmarshal( raw , &known ); err != nil { t.Fatal( err ) }

	same := func( name string , got []byte , want []byte ) {
		t.Helper()
		if len( want ) == 0 || !bytes.Equal( got , want ) { t.Errorf( "%s: got %x, want %x" , name , got , want ) }
	}
	secret , instance , doc := Key( known.SecretKey ) , UUID( known.Instance ) , UUID( known.Doc )
	doc_key := DocKey{ Key( known.DocKey ) }
	host := NewHostKeys( secret )
	keys := host.Instance( instance )
	root := instanceRoot( secret , instance )
	same( "host.records" , host.Records.key[ : ] , known.HostRecords )
	same( "instance root" , root[ : ] , known.InstanceRoot )
	same( "doc-keys" , keys.DocKeys.key[ : ] , known.DocKeys )
	same( "wrapped doc key" , seal( keys.DocKeys.key , known.Nonce , labelDocKey , doc[ : ] , doc_key.key[ : ] ) , known.WrappedDocKey )
	same( "sealed body" , seal( doc_key.key , known.Nonce , labelDocBody , bodyFields( doc , known.Revision ) , []byte( known.Body ) ) , known.SealedBody )

	opened , err := UnwrapDocKey( keys.DocKeys , doc , known.WrappedDocKey )
	if err != nil || opened != doc_key { t.Fatal( err ) }
	body , err := OpenBody( opened , doc , known.Revision , known.SealedBody )
	if err != nil || string( body ) != known.Body { t.Fatal( string( body ) , err ) }
}

func TestEveryChangedBitIsRefused( t *testing.T ) {
	key , place := RecordKey{ Key( RandomBytes( KeySize ) ) } , []byte( "place" )
	sealed := SealRecord( key , "people" , place , []byte( "value" ) )
	for index := range sealed {
		for bit := range 8 {
			changed := bytes.Clone( sealed )
			changed[ index ] ^= 1 << bit
			if value , err := OpenRecord( key , "people" , place , changed ); err != ErrCannotOpen || value != nil { t.Fatalf( "byte %d bit %d opened" , index , bit ) }
		}
	}
	for length := range sealed {
		if _ , err := OpenRecord( key , "people" , place , sealed[ :length ] ); err != ErrCannotOpen { t.Fatalf( "%d bytes opened" , length ) }
	}
	if _ , err := OpenRecord( key , "people" , place , append( bytes.Clone( sealed ) , 0 ) ); err != ErrCannotOpen { t.Fatal( "a longer one opened" ) }
	for algorithm := range 256 {
		changed := bytes.Clone( sealed )
		changed[ 0 ] = byte( algorithm )
		_ , err := OpenRecord( key , "people" , place , changed )
		if ( err == nil ) != ( algorithm == 1 ) { t.Fatalf( "algorithm %d: %v" , algorithm , err ) }
	}
	if _ , err := OpenRecord( key , "people" , place , make( []byte , 100 ) ); err != ErrCannotOpen { t.Fatal( "zeroes opened" ) }
}

func TestNothingOpensInAnotherPlace( t *testing.T ) {
	secret := Key( RandomBytes( KeySize ) )
	host , doc , other := NewHostKeys( secret ) , NewUUID() , NewUUID()
	sealed := SealRecord( host.Records , "people" , []byte( "place" ) , []byte( "value" ) )
	for name , open := range map[string]func() error{
		"bucket":          func() ( err error ) { _ , err = OpenRecord( host.Records , "links" , []byte( "place" ) , sealed ); return },
		"key":             func() ( err error ) { _ , err = OpenRecord( host.Records , "people" , []byte( "other" ) , sealed ); return },
		"border moved":    func() ( err error ) { _ , err = OpenRecord( host.Records , "peoplep" , []byte( "lace" ) , sealed ); return },
		"other database":  func() ( err error ) { _ , err = OpenRecord( host.Instance( doc ).Records , "people" , []byte( "place" ) , sealed ); return },
	} {
		if open() != ErrCannotOpen { t.Errorf( "a record opened with another %s" , name ) }
	}

	key := NewDocKey()
	body := SealBody( key , doc , 3 , []byte( "{}" ) )
	wrapped := WrapDocKey( host.Instance( doc ).DocKeys , doc , key )
	for name , open := range map[string]func() error{
		"doc":      func() ( err error ) { _ , err = OpenBody( key , other , 3 , body ); return },
		"revision": func() ( err error ) { _ , err = OpenBody( key , doc , 2 , body ); return },
		"doc key":  func() ( err error ) { _ , err = OpenBody( NewDocKey() , doc , 3 , body ); return },
		"wrapped for another doc":      func() ( err error ) { _ , err = UnwrapDocKey( host.Instance( doc ).DocKeys , other , wrapped ); return },
		"wrapped for another instance": func() ( err error ) { _ , err = UnwrapDocKey( host.Instance( other ).DocKeys , doc , wrapped ); return },
		// The same key and fields, so only the label differs.
		"label": func() ( err error ) { _ , err = open( key.key , labelRecord , bodyFields( doc , 3 ) , body ); return },
	} {
		if open() != ErrCannotOpen { t.Errorf( "opened with another %s" , name ) }
	}
}

func TestSealingTwiceGivesTwoValues( t *testing.T ) {
	key , doc := NewDocKey() , NewUUID()
	if bytes.Equal( SealBody( key , doc , 1 , nil ) , SealBody( key , doc , 1 , nil ) ) { t.Fatal( "a nonce was used twice" ) }
	body , err := OpenBody( key , doc , 1 , SealBody( key , doc , 1 , nil ) )
	if err != nil || body == nil || len( body ) != 0 { t.Fatal( body , err ) }
}

func TestEverySubkeyIsDifferent( t *testing.T ) {
	host := NewHostKeys( Key{ 1 } )
	seen := map[Key]bool{ { 1 }: true }
	add := func( key Key ) { if seen[ key ] { t.Error( "a key is used twice" ) }; seen[ key ] = true }
	add( host.Records.key ); add( host.PageFiles.key ); add( host.CSRF.key )
	for _ , id := range []UUID{ { 1 } , { 2 } } {
		keys := host.Instance( id )
		add( keys.Records.key ); add( keys.DocIDs.key ); add( keys.DocKeys.key )
	}
}

func TestKeysNeverShow( t *testing.T ) {
	key := Key{ 0xab , 0xcd , 171 }
	host := NewHostKeys( key )
	holder := struct{ Keys HostKeys; Pointer *DocKey; Instance InstanceKeys }{ host , &DocKey{ key } , host.Instance( UUID{} ) }
	digits := regexp.MustCompile( `[0-9]{2}|(?i)abcd` )
	for _ , value := range []any{ key , host , host.Records , host.PageFiles , host.CSRF , DocKey{ key } , &DocKey{ key } , host.Instance( UUID{} ) , host.Instance( UUID{} ).DocIDs , host.Instance( UUID{} ).DocKeys } {
		for _ , format := range []string{ "%v" , "%+v" , "%#v" , "%x" , "%s" , "%d" } {
			if text := fmt.Sprintf( format , value ); digits.MatchString( text ) { t.Errorf( "%s of %T shows %s" , format , value , text ) }
		}
	}
	if text := fmt.Sprintf( "%+v" , holder.Keys ); text != "[key]" { t.Error( text ) }
}

func TestHashes( t *testing.T ) {
	secret := RandomBytes( KeySize )
	if !SecretMatches( secret , HashSecret( secret ) ) || SecretMatches( RandomBytes( KeySize ) , HashSecret( secret ) ) || SecretMatches( nil , nil ) { t.Fatal( "secrets" ) }
	host := NewHostKeys( Key{ 1 } )
	first , second := host.Instance( UUID{ 1 } ).DocIDs , host.Instance( UUID{ 2 } ).DocIDs
	if !bytes.Equal( HashDocID( first , "k7" ) , HashDocID( first , "k7" ) ) || bytes.Equal( HashDocID( first , "k7" ) , HashDocID( second , "k7" ) ) { t.Fatal( "doc IDs" ) }
}

func TestUUID( t *testing.T ) {
	id := NewUUID()
	if !regexp.MustCompile( `^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$` ).MatchString( id.String() ) { t.Fatal( id ) }
	back , err := ParseUUID( id.String() )
	if err != nil || back != id { t.Fatal( err ) }
	raw , _ := json.Marshal( map[UUID]UUID{ id: id } )
	read := map[UUID]UUID{}
	if err := json.Unmarshal( raw , &read ); err != nil || read[ id ] != id { t.Fatal( string( raw ) , err ) }
	good := "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11"
	for _ , text := range []string{ "" , strings.ToUpper( good ) , strings.ReplaceAll( good , "-" , "" ) , "{" + good[ 1:35 ] + "}" , good + " " , strings.Replace( good , "-" , "0" , 1 ) , strings.Replace( good , "0" , "g" , 1 ) } {
		if _ , err := ParseUUID( text ); err != ErrNotUUID { t.Errorf( "took %q" , text ) }
	}
}
