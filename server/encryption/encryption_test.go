package encryption

import (
	bytes "bytes"
	parser "go/parser"
	token "go/token"
	fs "io/fs"
	os "os"
	filepath "path/filepath"
	strings "strings"
	testing "testing"
)

// One package to read is only worth something if no other one can seal or draw
// anything by itself.
func TestOnlyThisPackageImportsCrypto( t *testing.T ) {
	root , err := filepath.Abs( "../.." )
	if err != nil { t.Fatal( err ) }
	seen := 0
	err = filepath.WalkDir( root , func( path string , entry fs.DirEntry , walk_err error ) ( err error ) {
		if walk_err != nil { return walk_err }
		if entry.IsDir() && ( strings.HasPrefix( entry.Name() , "." ) || path == filepath.Join( root , "server" , "encryption" ) ) { return filepath.SkipDir }
		if entry.IsDir() || !strings.HasSuffix( path , ".go" ) || strings.HasSuffix( path , "_test.go" ) { return }
		source , err := os.ReadFile( path )
		if err != nil { return }
		file , err := parser.ParseFile( token.NewFileSet() , path , source , parser.ImportsOnly )
		if err != nil { return }
		seen++
		for _ , item := range file.Imports {
			name := strings.Trim( item.Path.Value , `"` )
			if name == "crypto" || strings.HasPrefix( name , "crypto/" ) || strings.HasPrefix( name , "golang.org/x/crypto" ) || strings.HasPrefix( name , "math/rand" ) {
				t.Errorf( "%s imports %s" , path , name )
			}
		}
		return
	} )
	if err != nil || seen < 5 { t.Fatal( seen , err ) }
}

func TestRandomBytes( t *testing.T ) {
	first , second := RandomBytes( KeySize ) , RandomBytes( KeySize )
	if len( first ) != KeySize || bytes.Equal( first , second ) || bytes.Equal( first , make( []byte , KeySize ) ) { t.Fatal( "not random" ) }
}
