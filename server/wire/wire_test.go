package wire

import (
	context "context"
	json "encoding/json"
	errors "errors"
	io "io"
	log "log"
	os "os"
	strings "strings"
	testing "testing"
	time "time"
)

const home = "https://lambda.example.com"

func TestMain( m *testing.M ) {
	log.SetOutput( io.Discard )
	os.Exit( m.Run() )
}

type fakeCallers struct{}

func ( fakeCallers ) ByKey( _ context.Context , key string ) ( caller *Caller , failure *Error ) {
	switch key {
	case "page":
		caller = &Caller{ Kind: Page }
	case "lambda":
		caller = &Caller{ Kind: Lambda }
	default:
		failure = KeyExpired()
	}
	return
}

func ( fakeCallers ) ByCookie( _ context.Context , cookie string ) ( caller *Caller , failure *Error ) {
	if cookie == "session" { caller = &Caller{ Kind: Session } } else { failure = NotSignedIn() }
	return
}

func ( fakeCallers ) GoodCSRF( _ *Caller , token string ) bool { return token == "good" }

type echoInput struct {
	Text  string          `input:"text,required"`
	Count int             `input:"count"`
	Base  *uint64         `input:"base"`
	Any   json.RawMessage `input:"any"`
	List  []string        `input:"list"`
}

func fake() ( dispatcher *Dispatcher ) {
	registry := NewRegistry()
	echo := func( _ context.Context , _ *Call , input echoInput ) ( any , error ) {
		return map[string]any{ "text": input.Text , "count": input.Count , "base": input.Base , "any": input.Any , "list": input.List } , nil
	}
	Register( registry , Verb{ Name: "test.echo" , For: Page } , echo )
	Register( registry , Verb{ Name: "links.look" , For: Anyone } , func( _ context.Context , call *Call , _ struct{} ) ( any , error ) { return nil , nil } )
	Register( registry , Verb{ Name: "session.me" , For: Session } , func( _ context.Context , call *Call , _ struct{} ) ( any , error ) { return nil , nil } )
	Register( registry , Verb{ Name: "session.end" , For: Session , Changes: true } , func( _ context.Context , call *Call , _ struct{} ) ( any , error ) { return nil , nil } )
	Register( registry , Verb{ Name: "docs.set" , For: Page | Lambda , Changes: true } , func( _ context.Context , call *Call , _ struct{} ) ( any , error ) { return call.ActionID , nil } )
	Register( registry , Verb{ Name: "test.wait" , For: Page } , func( ctx context.Context , _ *Call , _ struct{} ) ( any , error ) {
		<-ctx.Done()
		return nil , errors.Join( errors.New( "inside" ) , ctx.Err() )
	} )
	dispatcher = NewDispatcher( registry , fakeCallers{} , home )
	return
}

func text( value string ) *string { return &value }

func TestWhoMayUseWhat( t *testing.T ) {
	good , bad , null := text( home ) , text( "https://example.com" ) , text( "null" )
	for _ , sample := range []struct{ verb string; key *string; cookie string; origin *string; csrf string; want string }{
		{ "docs.set" , text( "page" ) , "" , good , "" , "" },
		{ "docs.set" , text( "lambda" ) , "" , nil , "" , "" },
		{ "docs.set" , text( "page" ) , "" , bad , "" , "wrong_origin" },
		{ "docs.set" , text( "page" ) , "" , null , "" , "wrong_origin" },
		{ "docs.set" , text( "old" ) , "session" , good , "good" , "key_expired" },
		{ "docs.set" , nil , "session" , good , "good" , "not_signed_in" },
		{ "test.echo" , text( "lambda" ) , "" , nil , "" , "not_allowed" },
		{ "session.me" , nil , "session" , good , "" , "" },
		{ "session.me" , nil , "session" , nil , "" , "wrong_origin" },
		{ "session.me" , nil , "session" , bad , "" , "wrong_origin" },
		{ "session.me" , nil , "" , good , "" , "not_signed_in" },
		{ "session.me" , text( "page" ) , "session" , good , "good" , "not_allowed" },
		{ "session.end" , nil , "session" , good , "good" , "" },
		{ "session.end" , nil , "session" , good , "" , "bad_csrf" },
		{ "session.end" , nil , "session" , good , "other" , "bad_csrf" },
		{ "session.end" , text( "page" ) , "session" , good , "good" , "not_allowed" },
		{ "links.look" , nil , "" , good , "" , "" },
		{ "links.look" , nil , "" , nil , "" , "wrong_origin" },
		{ "links.look" , nil , "" , null , "" , "wrong_origin" },
		{ "links.look" , text( "page" ) , "" , good , "" , "not_allowed" },
		{ "nothing.here" , nil , "" , nil , "" , "unknown_verb" },
	} {
		body , _ := json.Marshal( map[string]any{ "verb": sample.verb , "csrf": sample.csrf , "key": sample.key } )
		envelope := fake().Answer( t.Context() , Sent{ Body: body , Cookie: sample.cookie , Origin: sample.origin } )
		got := ""
		if envelope.Error != nil { got = envelope.Error.Code }
		if got != sample.want { t.Errorf( "%s with %s and origin %v: got %q, want %q" , sample.verb , body , sample.origin , got , sample.want ) }
	}
}

func echo( t *testing.T , input string ) ( envelope Envelope ) {
	t.Helper()
	envelope = fake().Answer( t.Context() , Sent{ Body: []byte( `{"verb":"test.echo","input":` + input + `}` ) , Bearer: text( "page" ) } )
	return
}

func TestInput( t *testing.T ) {
	for input , want := range map[string]string{
		`{"text":"a"}`: `{"any":null,"base":null,"count":0,"list":null,"text":"a"}`,
		`{"text":"<&>é\u00e9😀\ud83d\ude00","count":-3,"base":18446744073709551615,"list":["a"]}`: `{"any":null,"base":18446744073709551615,"count":-3,"list":["a"],"text":"<&>éé😀😀"}`,
		`{"text":"a","any":{"n":12345678901234567890.10,"z":null}}`: `{"any":{"n":12345678901234567890.10,"z":null},"base":null,"count":0,"list":null,"text":"a"}`,
		`{"text":"a","TEXT":"b","Count":4,"count":null}`: `{"any":null,"base":null,"count":0,"list":null,"text":"a"}`,
	} {
		if envelope := echo( t , input ); string( envelope.Result ) != want { t.Errorf( "%s gave %s" , input , envelope.JSON() ) }
	}
	for input , field := range map[string]string{
		`{}`: "text" , `{"text":null}`: "text" , `{"Text":"a"}`: "text" , `{"text":1}`: "text" , `{"text":"a","count":1.5}`: "count" ,
		`{"text":"a","count":"1"}`: "count" , `{"text":"a","base":-1}`: "base" , `{"text":"a","list":"a"}`: "list" , `{"text":"a","list":[1]}`: "list",
	} {
		envelope := echo( t , input )
		if envelope.Error == nil || envelope.Error.Code != "bad_input" || envelope.Error.Details[ "field" ] != field { t.Errorf( "%s gave %s" , input , envelope.JSON() ) }
	}
}

func TestCheckJSON( t *testing.T ) {
	for _ , good := range []string{
		`{}` , `{"a":{"a":{"a":1}},"b":[{"a":1},{"a":2}]}` , `{"a":["a","a","b"],"b":"a"}` , `[[],{},[{}],""]` , `{"a":"\\ud800"}` , `{"a":"\\\\","b":"\ud83d\ude00\n\""}` ,
		`{"a":[],"b":{}}` , `{"a":1e999}` , `{"":1," ":2}`,
	} {
		if problem := CheckJSON( []byte( good ) ); problem != "" { t.Errorf( "%s: %s" , good , problem ) }
	}
	for _ , bad := range []string{
		`` , `{` , `{}{}` , `{"a":1,}` , `{"a":1,"a":1}` , `{"a":[1,{"b":1,"b":2}]}` , `{"a":{},"a":{}}` , `{"a":[],"b":1,"a":2}` , `{"a":1,"\u0061":2}` ,
		`{"a":"\ud800"}` , `{"a":"\udc00"}` , `{"a":"\ud800\ud800"}` , `{"a":"\ud800x"}` , `{"a":"\\\ud800"}` , `{"\ud800":1}` , "{\"a\":\"\xff\"}" , "\ufeff{}" , `{"a":"\ud83d\n\ude00"}` , `{"a":{"b":"\udbff"}}`,
	} {
		if CheckJSON( []byte( bad ) ) == "" { t.Errorf( "took %s" , bad ) }
	}
	if CheckJSON( []byte( strings.Repeat( "[" , 3000000 ) ) ) == "" { t.Error( "took a very deep one" ) }
}

func TestActionIDIsKept( t *testing.T ) {
	id := "c1a7a1de-0d0b-4a53-8a53-1d1f3b1f0f77"
	envelope := fake().Answer( t.Context() , Sent{ Body: []byte( `{"verb":"docs.set","action_id":"` + id + `"}` ) , Bearer: text( "page" ) } )
	if string( envelope.Result ) != `"` + id + `"` { t.Fatal( string( envelope.JSON() ) ) }
}

func TestADeadlineStopsTheWork( t *testing.T ) {
	deadline := time.Now().UTC().Add( 100 * time.Millisecond ).Format( time.RFC3339Nano )
	started := time.Now()
	envelope := fake().Answer( t.Context() , Sent{ Body: []byte( `{"verb":"test.wait","deadline":"` + deadline + `"}` ) , Bearer: text( "page" ) } )
	if envelope.Error == nil || envelope.Error.Code != "timed_out" || time.Since( started ) > 3 * time.Second { t.Fatal( string( envelope.JSON() ) ) }
}

func TestARetryIsRoundedUp( t *testing.T ) {
	for wait , want := range map[time.Duration]int{ 1: 1 , time.Second: 1 , 1500 * time.Millisecond: 2 } {
		if got := TooManyRequests( wait ).RetryAfter; got != want { t.Errorf( "%s gave %d" , wait , got ) }
	}
}

// Whatever is sent, the answer is an envelope.
func FuzzRequest( f *testing.F ) {
	for _ , seed := range []string{ `{"verb":"test.echo","input":{"text":"a"},"key":"page"}` , `{"verb":"docs.set","key":"page","request_id":"0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11","deadline":"2999-01-01T00:00:00Z"}` , `{"a":"\ud83d\ude00"}` , `[]` , `null` } { f.Add( []byte( seed ) ) }
	dispatcher := fake()
	f.Fuzz( func( t *testing.T , body []byte ) {
		if strings.Contains( string( body ) , "wait" ) { return }
		raw := dispatcher.Answer( t.Context() , Sent{ Body: body , Origin: text( home ) , Cookie: "session" } ).JSON()
		envelope := map[string]json.RawMessage{}
		if CheckJSON( raw ) != "" || json.Unmarshal( raw , &envelope ) != nil || len( envelope ) != 3 || envelope[ "status" ] == nil || envelope[ "request_id" ] == nil { t.Fatalf( "%q gave %s" , body , raw ) }
		if strings.Contains( string( raw ) , "host_failed" ) { t.Fatalf( "%q broke the host" , body ) }
	} )
}
