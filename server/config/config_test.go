package config

import (
	bytes "bytes"
	errors "errors"
	os "os"
	filepath "path/filepath"
	reflect "reflect"
	strings "strings"
	testing "testing"
	time "time"

	encryption "projectlambda/server/encryption"
)

const good = "address: https://lambda.example.com\n"

func example( t *testing.T ) ( text string ) {
	t.Helper()
	raw , err := os.ReadFile( "../../config/config.example.yaml" )
	if err != nil { t.Fatal( err ) }
	text = string( raw )
	return
}

// Everything the example says has to be what the host does without it.
func TestExampleHoldsTheDefaults( t *testing.T ) {
	filled := strings.Replace( example( t ) , `address: ""` , `address: https://lambda.example.com` , 1 )
	from_example , warnings , problems := parse( []byte( filled ) , "/project" )
	if len( warnings ) > 0 || len( problems ) > 0 { t.Fatal( warnings , problems ) }
	from_nothing , _ , problems := parse( []byte( good ) , "/project" )
	if len( problems ) > 0 { t.Fatal( problems ) }
	if want := []Repo{ { Name: "test-apps" , Folder: "/project/test-apps" } }; !reflect.DeepEqual( from_example.Repos , want ) { t.Fatal( from_example.Repos ) }
	from_example.Repos = nil // no repo is a default
	if !reflect.DeepEqual( from_example , from_nothing ) { t.Fatalf( "\n%+v\n%+v" , from_example , from_nothing ) }
	if from_nothing.DocSize != 1000000 || from_nothing.LinkLasts != 30 * time.Minute || from_nothing.DataDir != "/project/data" { t.Fatalf( "%+v" , from_nothing ) }
}

func TestGoodFiles( t *testing.T ) {
	for name , text := range map[string]string{
		"only an address":     good,
		"localhost":           "address: http://localhost\n",
		"localhost and port":  "address: http://localhost:7363\n",
		"127.0.0.1 and port":  "address: http://127.0.0.1:7363\n",
		"empty sections":      good + "listen:\nsizes:\ndisk:\nrepos: {}\n",
		"a range of proxies":  good + "listen: {trusted_proxies: [172.31.27.0/24, \"::1\"]}\n",
		"no proxies":          good + "listen: {trusted_proxies: []}\n",
		"part of a processor": good + "docker: {cpus: 0.5}\n",
	} {
		t.Run( name , func( t *testing.T ) {
			_ , warnings , problems := parse( []byte( text ) , "/project" )
			if len( warnings ) > 0 || len( problems ) > 0 { t.Fatal( warnings , problems ) }
		} )
	}
}

func TestAddress( t *testing.T ) {
	for text , want := range map[string]string{
		"https://Lambda.Example.com": "https://lambda.example.com",
		"http://localhost:80":        "http://localhost",
	} {
		settings , _ , problems := parse( []byte( "address: " + text ) , "/project" )
		if len( problems ) > 0 || settings.Address != want { t.Errorf( "%s gave %q %v" , text , settings.Address , problems ) }
	}
	for _ , text := range []string{
		`""` , "lambda.example.com" , "http://lambda.example.com" , "https://lambda.example.com/" , "https://lambda.example.com/a" ,
		"https://lambda.example.com:8443" , "https://localhost" , "https://10.0.0.1" , "https://a_b.example.com" , "https://" ,
		"https://user@example.com" , "https://example.com?x" , "http://localhost:0" , "http://localhost:70000" , "http://localhost/" ,
		"http://localhost.example.com" , "ftp://example.com" , `"https://example.com; script-src *"` , `"https://example.com\n"`,
	} {
		_ , _ , problems := parse( []byte( "# a comment\naddress: " + text ) , "/project" )
		if len( problems ) != 1 || problems[ 0 ].Line != 2 { t.Errorf( "%s gave %v" , text , problems ) }
	}
}

func TestBadValuesNameTheirLine( t *testing.T ) {
	for _ , sample := range []struct{ text string; line int; says string }{
		{ "listen: {port: 80}" , 0 , "address" },
		{ good + "listen:\n  port: 0" , 3 , "listen.port" },
		{ good + "listen:\n  port: 65536" , 3 , "listen.port" },
		{ good + "listen:\n  port: 73.5" , 3 , "listen.port" },
		{ good + "listen:\n  port: [1]" , 3 , "listen.port" },
		{ good + "listen:\n  trusted_proxies: 127.0.0.1" , 3 , "listen.trusted_proxies" },
		{ good + "listen:\n  trusted_proxies: [everyone]" , 3 , "listen.trusted_proxies" },
		{ good + "listen: 7363" , 2 , "listen" },
		{ good + "sandboxes:\n  runner: firecracker" , 3 , "sandboxes.runner" },
		{ good + "signing_in:\n  tries: -1" , 3 , "signing_in.tries" },
		{ good + "signing_in:\n  link_lasts: 30" , 3 , "signing_in.link_lasts" },
		{ good + "signing_in:\n  link_lasts: 0m" , 3 , "signing_in.link_lasts" },
		{ good + "sizes:\n  doc: 1 MB" , 3 , "sizes.doc" },
		{ good + "sizes:\n  doc: -1MB" , 3 , "sizes.doc" },
		{ good + "sizes:\n  doc: 1.5MB" , 3 , "sizes.doc" },
		{ good + "sizes:\n  call: 99999999999999999GB" , 3 , "sizes.call" },
		{ good + "sizes:\n  batch: 0" , 3 , "sizes.batch" },
		{ good + "sizes:\n  doc: 7MB" , 3 , "sizes.doc" },
		{ good + "disk: lots" , 2 , "disk" },
		{ good + "disk: 1GB\ndisk: 2GB" , 3 , "twice" },
		{ good + "repos:\n  tools: {}" , 3 , "needs a folder" },
		{ good + "repos:\n  Tools: {folder: x}" , 3 , "lowercase" },
		{ good + "docker:\n  bind_address: all" , 3 , "docker.bind_address" },
		{ good + "docker:\n  network: a b" , 3 , "docker.network" },
		{ good + "docker:\n  subnet: 172.31.27.1/24" , 3 , "docker.subnet" },
		{ good + "docker:\n  gateway: 10.0.0.1" , 3 , "docker.gateway" },
		{ good + "docker:\n  cpus: NaN" , 3 , "docker.cpus" },
		{ good + "docker:\n  memory: 512" , 3 , "docker.memory" },
		{ "- a list" , 1 , "the file" },
	} {
		_ , _ , problems := parse( []byte( sample.text ) , "/project" )
		found := false
		for _ , problem := range problems {
			if problem.Line == sample.line && strings.Contains( problem.Message , sample.says ) { found = true }
		}
		if !found { t.Errorf( "%q gave %v" , sample.text , problems ) }
	}
}

func TestBrokenYAMLNamesItsLine( t *testing.T ) {
	_ , _ , problems := parse( []byte( good + "listen: {port: 1\nsizes: ]" ) , "/project" )
	if len( problems ) != 1 || !strings.Contains( problems[ 0 ].Message , "line " ) { t.Fatal( problems ) }
}

func TestEveryMistakeIsNamedAtOnce( t *testing.T ) {
	_ , _ , problems := parse( []byte( "address: x\nlisten: {port: x}\ndisk: x" ) , "/project" )
	if len( problems ) != 3 { t.Fatal( problems ) }
}

func TestUnknownKeysAreWarnings( t *testing.T ) {
	_ , warnings , problems := parse( []byte( good + "backups: {to: drive}\nlisten:\n  prot: 80\nrepos:\n  a: {folder: a, token: b}" ) , "/project" )
	if len( problems ) > 0 { t.Fatal( problems ) }
	got := []string{}
	for _ , warning := range warnings { got = append( got , strings.SplitN( warning.String() , " is " , 2 )[ 0 ] ) }
	want := []string{ "line 4: listen.prot" , "line 6: repos.a.token" , "line 2: backups" }
	if !reflect.DeepEqual( got , want ) { t.Fatal( got ) }
}

func folder( t *testing.T ) ( path string ) {
	t.Helper()
	path = filepath.Join( t.TempDir() , "config" , "config.yaml" )
	return
}

func TestInitMakesBothFilesAndKeepsThem( t *testing.T ) {
	path := folder( t )
	out := bytes.Buffer{}
	if err := initialize( path , "http://localhost:7363" , []byte( example( t ) ) , &out ); err != nil { t.Fatal( err ) }
	settings , _ , err := LoadFile( path )
	if err != nil { t.Fatal( err ) }
	if settings.Address != "http://localhost:7363" || settings.HTTPS { t.Fatalf( "%+v" , settings ) }
	first , created , err := LoadSecret( settings )
	if err != nil || created || first == ( encryption.Key{} ) { t.Fatal( created , err ) }
	for _ , file := range []string{ settings.File , settings.SecretFile } {
		info , err := os.Stat( file )
		if err != nil || info.Mode().Perm() != 0o600 { t.Fatal( file , info.Mode() , err ) }
	}
	before , _ := os.ReadFile( path )
	if err := initialize( path , "http://localhost:1" , []byte( example( t ) ) , &out ); err != nil { t.Fatal( err ) }
	after , _ := os.ReadFile( path )
	second , _ , _ := LoadSecret( settings )
	if !bytes.Equal( before , after ) || first != second { t.Fatal( "a second init changed something" ) }
	left , _ := filepath.Glob( filepath.Join( filepath.Dir( path ) , ".*" ) )
	if len( left ) > 0 { t.Fatal( left ) }
}

func TestInitWithoutAnAddressDoesNotStart( t *testing.T ) {
	path := folder( t )
	if err := initialize( path , "" , []byte( example( t ) ) , &bytes.Buffer{} ); err != nil { t.Fatal( err ) }
	_ , _ , err := LoadFile( path )
	if err == nil || !strings.Contains( err.Error() , "https://lambda.example.com" ) { t.Fatal( err ) }
	if err := initialize( folder( t ) , "lambda.example.com" , []byte( example( t ) ) , &bytes.Buffer{} ); err == nil { t.Fatal( "took a bad address" ) }
}

func TestMissingFile( t *testing.T ) {
	_ , _ , err := LoadFile( folder( t ) )
	if !errors.Is( err , ErrMissing ) { t.Fatal( err ) }
}

func TestSecretIsNeverReplaced( t *testing.T ) {
	root := t.TempDir()
	settings := &Settings{ SecretFile: filepath.Join( root , "secret.key" ) , DataDir: root }
	database := filepath.Join( root , "host.db" )
	if err := os.WriteFile( database , nil , 0o600 ); err != nil { t.Fatal( err ) }
	if _ , _ , err := LoadSecret( settings ); err == nil { t.Fatal( "made a new key beside a database" ) }
	if err := os.Remove( database ); err != nil { t.Fatal( err ) }
	for _ , text := range []string{ "" , "zz" , strings.Repeat( "a" , 63 ) , strings.Repeat( "a" , 66 ) } {
		if err := os.WriteFile( settings.SecretFile , []byte( text ) , 0o600 ); err != nil { t.Fatal( err ) }
		if key , _ , err := LoadSecret( settings ); err == nil || key != ( encryption.Key{} ) { t.Errorf( "took %q" , text ) }
	}
}

func TestShellValuesAreQuoted( t *testing.T ) {
	if got := quote( "a'; rm -rf $HOME `x`" ); got != `'a'\''; rm -rf $HOME `+"`x`'" { t.Fatal( got ) }
}
