package web

import (
	bufio "bufio"
	bytes "bytes"
	context "context"
	json "encoding/json"
	fmt "fmt"
	io "io"
	log "log"
	net "net"
	http "net/http"
	os "os"
	filepath "path/filepath"
	reflect "reflect"
	strings "strings"
	testing "testing"

	config "projectlambda/server/config"
	wire "projectlambda/server/wire"
)

// testCallers knows one page and one lambda.
type testCallers struct{ wire.Nobody }

func ( testCallers ) ByKey( _ context.Context , key string ) ( caller *wire.Caller , failure *wire.Error ) {
	switch key {
	case "page-key":
		caller = &wire.Caller{ Kind: wire.Page }
	case "lambda-key":
		caller = &wire.Caller{ Kind: wire.Lambda }
	default:
		failure = wire.KeyExpired()
	}
	return
}

func newServer( settings *config.Settings ) ( server *Server ) {
	registry := wire.NewRegistry()
	wire.RegisterDescribe( registry , wire.Limits{ Doc: 1000000 , Call: settings.CallSize , Batch: 500 } )
	wire.Register( registry , wire.Verb{ Name: "test.panic" , For: wire.Page } , func( context.Context , *wire.Call , struct{} ) ( result any , err error ) { panic( "private details" ) } )
	wire.Register( registry , wire.Verb{ Name: "test.fail" , For: wire.Page } , func( context.Context , *wire.Call , struct{} ) ( result any , err error ) {
		err = fmt.Errorf( "private details" )
		return
	} )
	server = New( settings , wire.NewDispatcher( registry , testCallers{} , settings.Address ) )
	return
}

type contractExample struct {
	About string `json:"about"`
	As    string `json:"as"`
	HTTP  struct {
		Method  string            `json:"method"`
		Headers map[string]string `json:"headers"`
	} `json:"http"`
	Request map[string]any `json:"request"`
	Body    *string        `json:"body"`
	Answer  map[string]any `json:"answer"`
}

func TestContract( t *testing.T ) {
	address , _ := start( t , testSettings() )
	files , err := filepath.Glob( "../../tests/contract/*.json" )
	if err != nil || len( files ) < 30 { t.Fatal( len( files ) , err ) }
	for _ , file := range files {
		t.Run( strings.TrimSuffix( filepath.Base( file ) , ".json" ) , func( t *testing.T ) {
			raw , err := os.ReadFile( file )
			if err != nil { t.Fatal( err ) }
			example := contractExample{}
			decoder := json.NewDecoder( bytes.NewReader( raw ) )
			decoder.DisallowUnknownFields()
			if err = decoder.Decode( &example ); err != nil { t.Fatal( err ) }

			body := ""
			if example.Body != nil { body = *example.Body } else {
				text , _ := json.Marshal( example.Request )
				body = string( text )
			}
			method := http.MethodPost
			if example.HTTP.Method != "" { method = example.HTTP.Method }
			request , err := http.NewRequest( method , address + apiPath , strings.NewReader( body ) )
			if err != nil { t.Fatal( err ) }
			request.Header.Set( "Content-Type" , "application/json" )
			switch example.As {
			case "page":
				request.Header.Set( "Origin" , "https://lambda.example.com" )
				if example.Request != nil && example.HTTP.Headers[ "Authorization" ] != "" {
					example.Request[ "key" ] = "page-key"
					text , _ := json.Marshal( example.Request )
					request.Body = io.NopCloser( bytes.NewReader( text ) )
					request.ContentLength = int64( len( text ) )
				}
				request.Header.Set( "Authorization" , "Bearer page-key" )
			case "lambda":
				request.Header.Set( "Authorization" , "Bearer lambda-key" )
			case "nobody":
			default:
				t.Fatalf( "nobody is called %q" , example.As )
			}
			for name , value := range example.HTTP.Headers { request.Header.Set( name , value ) }

			answer , err := http.DefaultClient.Do( request )
			if err != nil { t.Fatal( err ) }
			got := readEnvelope( t , answer )
			if problem := compare( "answer" , example.Answer , got ); problem != "" { t.Errorf( "%s\n%s\n got %v" , example.About , problem , got ) }
			if answer.Header.Get( "Access-Control-Allow-Origin" ) != "" { t.Error( "another site may read this" ) }
		} )
	}
}

// readEnvelope checks what is true of every envelope.
func readEnvelope( t *testing.T , answer *http.Response ) ( envelope map[string]any ) {
	t.Helper()
	defer answer.Body.Close()
	raw , err := io.ReadAll( answer.Body )
	if err != nil { t.Fatal( err ) }
	if answer.Header.Get( "Content-Type" ) != "application/json" { t.Errorf( "Content-Type is %s" , answer.Header.Get( "Content-Type" ) ) }
	if err = json.Unmarshal( raw , &envelope ); err != nil { t.Fatalf( "%d %q: %v" , answer.StatusCode , raw , err ) }
	if envelope[ "status" ] != float64( answer.StatusCode ) { t.Errorf( "HTTP says %d, and the envelope %v" , answer.StatusCode , envelope[ "status" ] ) }
	parts := 0
	for _ , name := range []string{ "result" , "job" , "error" } { if _ , found := envelope[ name ]; found { parts++ } }
	if id , _ := envelope[ "request_id" ].( string ); parts != 1 || len( id ) != 36 || len( envelope ) != 3 { t.Errorf( "not an envelope: %s" , raw ) }
	return
}

// compare says where got is not what was wanted. "*" takes any value but null.
func compare( path string , want any , got any ) ( problem string ) {
	if want == "*" {
		if got == nil { problem = path + " is missing" }
		return
	}
	wanted , is_object := want.( map[string]any )
	if !is_object {
		if !reflect.DeepEqual( want , got ) { problem = fmt.Sprintf( "%s: want %v, got %v" , path , want , got ) }
		return
	}
	object , _ := got.( map[string]any )
	for name := range object { if _ , found := wanted[ name ]; !found { problem = path + "." + name + " should not be there" } }
	for name , value := range wanted {
		if problem == "" { problem = compare( path + "." + name , value , object[ name ] ) }
	}
	return
}

func post( t *testing.T , address string , body string , header ...string ) ( envelope map[string]any , answer *http.Response ) {
	t.Helper()
	request , err := http.NewRequest( http.MethodPost , address + apiPath , strings.NewReader( body ) )
	if err != nil { t.Fatal( err ) }
	request.Header.Set( "Content-Type" , "application/json" )
	request.Header.Set( "Authorization" , "Bearer page-key" )
	for index := 0; index + 1 < len( header ); index += 2 { request.Header.Set( header[ index ] , header[ index + 1 ] ) }
	answer , err = http.DefaultClient.Do( request )
	if err != nil { t.Fatal( err ) }
	envelope = readEnvelope( t , answer )
	return
}

func code( envelope map[string]any ) ( result string ) {
	failure , _ := envelope[ "error" ].( map[string]any )
	result , _ = failure[ "code" ].( string )
	return
}

func TestSizes( t *testing.T ) {
	address , _ := start( t , testSettings() )
	const limit = 6000000
	sized := func( size int ) ( body string ) {
		const before , after = `{"verb":"host.describe","input":{"a":"` , `"}}`
		body = before + strings.Repeat( "a" , size - len( before ) - len( after ) ) + after
		return
	}
	if envelope , _ := post( t , address , sized( limit ) ); envelope[ "status" ] != 200.0 { t.Fatal( envelope ) }
	for _ , size := range []int{ limit + 1 , limit + 100000 , 20000000 } {
		envelope , _ := post( t , address , sized( size ) )
		failure , _ := envelope[ "error" ].( map[string]any )
		if code( envelope ) != "too_big" || !reflect.DeepEqual( failure[ "details" ] , map[string]any{ "limit": 6000000.0 , "size": float64( size ) } ) { t.Errorf( "%d: %v" , size , envelope ) }
	}
}

// A body without a length, and one that stops halfway.
func TestOddBodies( t *testing.T ) {
	address , _ := start( t , testSettings() )
	send := func( body io.Reader , length int64 ) ( envelope map[string]any , err error ) {
		request , _ := http.NewRequest( http.MethodPost , address + apiPath , body )
		request.ContentLength = length
		request.Header.Set( "Content-Type" , "application/json" )
		request.Header.Set( "Authorization" , "Bearer page-key" )
		answer , err := http.DefaultClient.Do( request )
		if err == nil { envelope = readEnvelope( t , answer ) }
		return
	}
	if envelope , err := send( io.NopCloser( strings.NewReader( `{"verb":"host.describe"}` ) ) , -1 ); err != nil || envelope[ "status" ] != 200.0 { t.Error( envelope , err ) }
	envelope , err := send( io.NopCloser( strings.NewReader( strings.Repeat( "a" , 7000000 ) ) ) , -1 )
	if err != nil || code( envelope ) != "too_big" { t.Error( envelope , err ) }
	// The connection is still good for the next request after all that.
	if envelope , _ := post( t , address , `{"verb":"host.describe"}` ); envelope[ "status" ] != 200.0 { t.Error( envelope ) }

	connection , err := net.Dial( "tcp" , strings.TrimPrefix( address , "http://" ) )
	if err != nil { t.Fatal( err ) }
	defer connection.Close()
	fmt.Fprintf( connection , "POST %s HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nAuthorization: Bearer page-key\r\nContent-Length: 200000\r\n\r\n{" , apiPath )
	connection.( *net.TCPConn ).CloseWrite()
	answer , err := http.ReadResponse( bufio.NewReader( connection ) , nil )
	if err != nil { t.Fatal( err ) }
	if envelope := readEnvelope( t , answer ); code( envelope ) != "bad_request" { t.Error( envelope ) }
}

func TestLongHeaders( t *testing.T ) {
	address , _ := start( t , testSettings() )
	if envelope , _ := post( t , address , `{"verb":"host.describe"}` , "Cookie" , "other=" + strings.Repeat( "a" , 12000 ) ); envelope[ "status" ] != 200.0 { t.Fatal( envelope ) }
	if envelope , _ := post( t , address , `{"verb":"host.describe"}` , "Cookie" , "other=" + strings.Repeat( "a" , 20000 ) ); code( envelope ) != "bad_request" { t.Fatal( envelope ) }
}

func TestTooManyCallsIsAnEnvelope( t *testing.T ) {
	server := newServer( testSettings() )
	request := func() ( answer *http.Response ) {
		sent , _ := http.NewRequest( http.MethodPost , apiPath , strings.NewReader( "{}" ) )
		sent.Header.Set( "Content-Type" , "application/json" )
		answer , err := server.app.Test( sent )
		if err != nil { t.Fatal( err ) }
		return
	}
	for range generalLimit { request() }
	answer := request()
	envelope := readEnvelope( t , answer )
	failure , _ := envelope[ "error" ].( map[string]any )
	if code( envelope ) != "too_many_requests" || fmt.Sprint( failure[ "retry_after" ] ) != answer.Header.Get( "Retry-After" ) || answer.Header.Get( "Retry-After" ) == "" { t.Fatal( envelope , answer.Header ) }
}

// Nothing that a caller sent, and nothing from inside, reaches the other side.
func TestNothingPrivateGetsOut( t *testing.T ) {
	written := bytes.Buffer{}
	log.SetOutput( &written )
	t.Cleanup( func() { log.SetOutput( os.Stderr ) } )
	server := newServer( testSettings() )
	for _ , verb := range []string{ "test.panic" , "test.fail" , "secretverb.secretverb" , "host.describe" } {
		body := `{"verb":"` + verb + `","key":"page-key","csrf":"secretcsrf","input":{"secretname":"secretvalue"}}`
		sent , _ := http.NewRequest( http.MethodPost , apiPath , strings.NewReader( body ) )
		sent.Header.Set( "Content-Type" , "application/json" )
		sent.Header.Set( "Cookie" , "__Host-lambda=secretcookie" )
		answer , err := server.app.Test( sent )
		if err != nil { t.Fatal( err ) }
		raw , _ := io.ReadAll( answer.Body )
		if strings.Contains( string( raw ) , "private" ) || strings.HasPrefix( verb , "test." ) && !strings.Contains( string( raw ) , "host_failed" ) { t.Errorf( "%s answered %s" , verb , raw ) }
	}
	text := written.String()
	if strings.Contains( text , "secret" ) || strings.Contains( text , "page-key" ) { t.Errorf( "the log has it:\n%s" , text ) }
	if strings.Count( text , "[call]" ) != 4 || !strings.Contains( text , "host.describe 200" ) { t.Errorf( "the log misses calls:\n%s" , text ) }
}
