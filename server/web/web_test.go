package web

import (
	context "context"
	fmt "fmt"
	io "io"
	net "net"
	http "net/http"
	httptest "net/http/httptest"
	strings "strings"
	testing "testing"
	time "time"

	fiber "github.com/gofiber/fiber/v3"

	config "projectlambda/server/config"
)

func testSettings() ( settings *config.Settings ) {
	settings = &config.Settings{
		Address: "https://lambda.example.com" , HTTPS: true , ListenHost: "127.0.0.1" ,
		TrustedProxies: []string{ "127.0.0.1" } , CallSize: 6000000,
	}
	return
}

const (
	shellCSP = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; frame-src https://lambda.example.com; frame-ancestors 'none'; form-action 'none'; base-uri 'none'"
	otherCSP = "default-src 'none'; frame-ancestors 'none'"
	features = "camera=(), microphone=(), geolocation=(), payment=(), usb=()"
)

func pageCSP( secret string ) ( policy string ) {
	files := "https://lambda.example.com/_host/files/" + secret + "/"
	library := "https://lambda.example.com/_host/lib/"
	policy = "sandbox allow-scripts allow-forms allow-modals; default-src 'none'; script-src " + files + " " + library +
		"; style-src " + files + " " + library + "; img-src " + files + " " + library + " data: blob:; media-src " + files +
		" blob:; font-src " + files + " " + library + "; connect-src " + files +
		"; worker-src blob:; form-action 'none'; base-uri 'none'; frame-ancestors https://lambda.example.com"
	return
}

func TestHeadersOnEveryKindOfPath( t *testing.T ) {
	server := New( testSettings() )
	shell := []string{ shellCSP , features , "DENY" , "" , "same-origin" , "private, no-store" }
	other := []string{ otherCSP , "" , "DENY" , "" , "same-origin" , "private, no-store" }
	page := []string{ pageCSP( "abc_-1" ) , "" , "" , "*" , "cross-origin" , "private, no-cache" }
	names := []string{ "Content-Security-Policy" , "Permissions-Policy" , "X-Frame-Options" , "Access-Control-Allow-Origin" , "Cross-Origin-Resource-Policy" , "Cache-Control" }
	for path , want := range map[string][]string{
		"/":                             shell,
		"/todo":                         shell,
		"/todo/card/k7":                 shell,
		"/_hostile":                     shell,
		"/_HOST/files/abc/x":            shell,
		"/_host/sign-in":                shell,
		"/_host/setup":                  shell,
		"/_host/account":                shell,
		"/_host/shell/shell.js":         { otherCSP , "" , "DENY" , "" , "same-origin" , "private, no-cache" },
		"/_host/lib/host.js":            { otherCSP , "" , "DENY" , "*" , "cross-origin" , "private, no-cache" },
		"/_host/files/abc_-1/index.html": page,
		"/_host/files/abc_-1/a/b.js":    page,
		"/_host/files/abc;%20x/a":       other,
		"/_host/files/abc":              other,
		"/_host/files//a":               other,
		"/_host/api":                    other,
		"/_host/health":                 other,
		"/_host":                        other,
		"/_host/":                       other,
		"/_host/nothing":                other,
		"/_host/sign-in/":               other,
	} {
		answer , err := server.app.Test( httptest.NewRequest( http.MethodGet , path , nil ) )
		if err != nil { t.Fatal( err ) }
		for index , name := range names {
			if got := answer.Header.Get( name ); got != want[ index ] { t.Errorf( "%s %s:\n got %q\nwant %q" , path , name , got , want[ index ] ) }
		}
		for name , value := range map[string]string{
			"X-Content-Type-Options": "nosniff" , "X-Robots-Tag": "noindex, nofollow" , "Referrer-Policy": "no-referrer" ,
			"Strict-Transport-Security": "max-age=31536000" , "Cross-Origin-Embedder-Policy": "" , "Server": "",
		} {
			if got := answer.Header.Get( name ); got != value { t.Errorf( "%s %s: got %q" , path , name , got ) }
		}
	}
}

func TestNoHTTPSPromiseInDevelopment( t *testing.T ) {
	settings := testSettings()
	settings.Address , settings.HTTPS = "http://localhost:7363" , false
	request := httptest.NewRequest( http.MethodGet , "/" , nil )
	request.Header.Set( "X-Forwarded-Proto" , "https" )
	answer , err := New( settings ).app.Test( request )
	if err != nil { t.Fatal( err ) }
	if got := answer.Header.Get( "Strict-Transport-Security" ); got != "" { t.Fatal( got ) }
}

func TestPanicSaysNothing( t *testing.T ) {
	server := New( testSettings() )
	server.app.Get( "/panic" , func( fiber.Ctx ) error { panic( "private details" ) } )
	answer , err := server.app.Test( httptest.NewRequest( http.MethodGet , "/panic" , nil ) )
	if err != nil { t.Fatal( err ) }
	body , _ := io.ReadAll( answer.Body )
	if answer.StatusCode != 500 || string( body ) != "Internal Server Error" { t.Fatal( answer.StatusCode , string( body ) ) }
}

func TestLimits( t *testing.T ) {
	limits := NewLimits()
	now := time.Unix( 1000 , 0 )
	limits.now = func() time.Time { return now }
	for range 3 {
		if wait := limits.Take( "a" , "one" , 3 ); wait != 0 { t.Fatal( wait ) }
	}
	now = now.Add( 20 * time.Second )
	if wait := limits.Take( "a" , "one" , 3 ); wait != 40 * time.Second { t.Fatal( wait ) }
	if limits.Take( "a" , "two" , 3 ) != 0 || limits.Take( "b" , "one" , 3 ) != 0 { t.Fatal( "budgets are shared" ) }
	now = now.Add( 40 * time.Second )
	if wait := limits.Take( "a" , "one" , 3 ); wait != 0 { t.Fatal( wait ) }
	now = now.Add( 5 * time.Minute )
	limits.Take( "a" , "three" , 3 )
	if len( limits.counts ) != 1 { t.Fatal( len( limits.counts ) ) }
	if wholeSeconds( 1 ) != 1 || wholeSeconds( 1500 * time.Millisecond ) != 2 { t.Fatal( "rounds down" ) }
}

func TestVisitorOf( t *testing.T ) {
	for ip , want := range map[string]string{
		"203.0.113.9": "203.0.113.9" , "::ffff:203.0.113.9": "203.0.113.9" ,
		"2001:db8:1:2:3:4:5:6": "2001:db8:1:2::/64" , "2001:db8:1:2::9": "2001:db8:1:2::/64" , "": "",
	} {
		if got := visitorOf( ip ); got != want { t.Errorf( "%s gave %s" , ip , got ) }
	}
}

// start runs a server on a free port, with one more route that says who the
// visitor is.
func start( t *testing.T , settings *config.Settings ) ( address string , stop func() error ) {
	t.Helper()
	free , err := net.Listen( "tcp" , "127.0.0.1:0" )
	if err != nil { t.Fatal( err ) }
	settings.Port = free.Addr().( *net.TCPAddr ).Port
	free.Close()
	server := New( settings )
	server.app.Get( "/who" , func( c fiber.Ctx ) error { return c.SendString( visitor( c ) ) } )
	server.app.Get( "/slow" , func( c fiber.Ctx ) error { time.Sleep( 300 * time.Millisecond ); return c.SendString( "done" ) } )
	ctx , cancel := context.WithCancel( context.Background() )
	ended := make( chan error , 1 )
	go func() { ended <- server.Serve( ctx ) }()
	stop = func() ( err error ) { cancel(); err = <-ended; ended <- nil; return }
	t.Cleanup( func() { stop() } )
	address = fmt.Sprintf( "http://127.0.0.1:%d" , settings.Port )
	for range 100 {
		if err = CheckHealth( settings.Port ); err == nil { return }
		time.Sleep( 20 * time.Millisecond )
	}
	t.Fatal( err )
	return
}

func get( t *testing.T , address string , header ...string ) ( status int , body string , answer *http.Response ) {
	t.Helper()
	request , err := http.NewRequest( http.MethodGet , address , nil )
	if err != nil { t.Fatal( err ) }
	for index := 0; index + 1 < len( header ); index += 2 { request.Header.Add( header[ index ] , header[ index + 1 ] ) }
	answer , err = http.DefaultClient.Do( request )
	if err != nil { t.Fatal( err ) }
	defer answer.Body.Close()
	raw , _ := io.ReadAll( answer.Body )
	status , body = answer.StatusCode , string( raw )
	return
}

func TestVisitorAddressIsBelievedOnlyFromTheTunnel( t *testing.T ) {
	trusted , _ := start( t , testSettings() )
	settings := testSettings()
	settings.TrustedProxies = []string{ "172.31.27.1" }
	untrusted , _ := start( t , settings )
	for _ , sample := range []struct{ address string; header []string; want string }{
		{ trusted , []string{ "CF-Connecting-IP" , "203.0.113.9" } , "203.0.113.9" },
		{ trusted , []string{ "CF-Connecting-IP" , "2001:db8:1:2:3:4:5:6" } , "2001:db8:1:2::/64" },
		{ trusted , []string{ "CF-Connecting-IP" , "not an address" } , "127.0.0.1" },
		{ trusted , []string{ "X-Forwarded-For" , "203.0.113.9" } , "127.0.0.1" },
		{ trusted , nil , "127.0.0.1" },
		{ untrusted , []string{ "CF-Connecting-IP" , "203.0.113.9" } , "127.0.0.1" },
	} {
		if _ , got , _ := get( t , sample.address + "/who" , sample.header... ); got != sample.want { t.Errorf( "%v gave %q" , sample.header , got ) }
	}
}

func TestTooManyRequests( t *testing.T ) {
	address , _ := start( t , testSettings() )
	for range generalLimit {
		if status , _ , _ := get( t , address + "/who" , "CF-Connecting-IP" , "203.0.113.9" ); status != 200 { t.Fatal( status ) }
	}
	status , _ , answer := get( t , address + "/who" , "CF-Connecting-IP" , "203.0.113.9" )
	if status != 429 || answer.Header.Get( "Retry-After" ) == "" || answer.Header.Get( "X-Frame-Options" ) != "DENY" { t.Fatal( status , answer.Header ) }
	if status , _ , _ := get( t , address + "/who" , "CF-Connecting-IP" , "203.0.113.10" ); status != 200 { t.Fatal( status ) }
}

func TestStopFinishesOpenRequests( t *testing.T ) {
	address , stop := start( t , testSettings() )
	body := make( chan string )
	go func() {
		answer , err := http.Get( address + "/slow" )
		if err != nil { body <- err.Error(); return }
		defer answer.Body.Close()
		raw , _ := io.ReadAll( answer.Body )
		body <- string( raw )
	}()
	time.Sleep( 100 * time.Millisecond )
	if err := stop(); err != nil { t.Fatal( err ) }
	if got := <-body; got != "done" { t.Fatal( got ) }
}

func TestPortInUseIsAnError( t *testing.T ) {
	settings := testSettings()
	start( t , settings )
	second := *settings
	if err := New( &second ).Serve( t.Context() ); err == nil || !strings.Contains( err.Error() , "in use" ) { t.Fatal( err ) }
}
