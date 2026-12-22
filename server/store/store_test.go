package store

import (
	bytes "bytes"
	errors "errors"
	io "io/fs"
	os "os"
	filepath "path/filepath"
	reflect "reflect"
	strings "strings"
	testing "testing"

	bbolt "go.etcd.io/bbolt"

	encryption "projectlambda/server/encryption"
)

type record struct {
	Name string `json:"name"`
}

func newKeys() ( keys encryption.HostKeys ) {
	keys = encryption.NewHostKeys( encryption.Key( encryption.RandomBytes( encryption.KeySize ) ) )
	return
}

func check( t *testing.T , err error ) {
	t.Helper()
	if err != nil { t.Fatal( err ) }
}

func openTest( t *testing.T ) ( database *Database , dir string , keys encryption.HostKeys ) {
	t.Helper()
	dir , keys = t.TempDir() , newKeys()
	database , err := OpenHost( dir , keys )
	check( t , err )
	t.Cleanup( func() { database.Close() } )
	return
}

func TestRecords( t *testing.T ) {
	database , dir , keys := openTest( t )
	check( t , database.Update( func( tx *Tx ) error { return tx.Put( People , []byte( "a" ) , record{ "Sam" } ) } ) )
	check( t , database.Close() )
	database , err := OpenHost( dir , keys )
	check( t , err )
	defer database.Close()
	check( t , database.View( func( tx *Tx ) ( err error ) {
		got := record{}
		found , err := tx.Get( People , []byte( "a" ) , &got )
		if !found || got.Name != "Sam" { t.Error( found , got ) }
		if found , _ := tx.Get( People , []byte( "b" ) , &got ); found { t.Error( "found nothing" ) }
		return
	} ) )
	check( t , database.Update( func( tx *Tx ) error { return tx.Delete( People , []byte( "a" ) ) } ) )
	check( t , database.View( func( tx *Tx ) ( err error ) {
		if found , _ := tx.Get( People , []byte( "a" ) , &record{} ); found { t.Error( "still there" ) }
		return
	} ) )
}

func TestAnErrorUndoesEverything( t *testing.T ) {
	database , _ , _ := openTest( t )
	stop := errors.New( "stop" )
	err := database.Update( func( tx *Tx ) error {
		check( t , tx.Put( People , []byte( "a" ) , record{ "Sam" } ) )
		check( t , tx.Put( Links , []byte( "b" ) , record{ "link" } ) )
		return stop
	} )
	if err != stop { t.Fatal( err ) }
	check( t , database.View( func( tx *Tx ) ( err error ) {
		first , _ := tx.Get( People , []byte( "a" ) , &record{} )
		second , _ := tx.Get( Links , []byte( "b" ) , &record{} )
		if first || second { t.Error( "something stayed" ) }
		return
	} ) )
}

func TestEach( t *testing.T ) {
	database , _ , _ := openTest( t )
	check( t , database.Update( func( tx *Tx ) ( err error ) {
		for _ , place := range []string{ "a1" , "a2" , "a3" , "b1" } { check( t , tx.Put( People , []byte( place ) , record{ place } ) ) }
		return
	} ) )
	for _ , sample := range []struct{ prefix , after string; most int; want []string }{
		{ "" , "" , 9 , []string{ "a1" , "a2" , "a3" , "b1" } },
		{ "a" , "" , 9 , []string{ "a1" , "a2" , "a3" } },
		{ "a" , "a1" , 9 , []string{ "a2" , "a3" } },
		{ "a" , "a1" , 1 , []string{ "a2" } },
		{ "a" , "a15" , 9 , []string{ "a2" , "a3" } },
		{ "a" , "a3" , 9 , nil },
		{ "b" , "a1" , 9 , []string{ "b1" } },
		{ "c" , "" , 9 , nil },
	} {
		var got []string
		check( t , database.View( func( tx *Tx ) error {
			return tx.Each( People , []byte( sample.prefix ) , []byte( sample.after ) , func( place []byte , read func( any ) error ) ( more bool , err error ) {
				value := record{}
				err = read( &value )
				if value.Name != string( place ) { t.Error( value , place ) }
				got = append( got , value.Name )
				more = len( got ) < sample.most
				return
			} )
		} ) )
		if !reflect.DeepEqual( got , sample.want ) { t.Errorf( "%+v gave %v" , sample , got ) }
	}
}

func TestAWrongKeyStopsTheStart( t *testing.T ) {
	database , dir , _ := openTest( t )
	check( t , database.Update( func( tx *Tx ) error { return tx.Put( Sessions , []byte( "a" ) , record{ "Sam" } ) } ) )
	check( t , database.Close() )
	_ , err := OpenHost( dir , newKeys() )
	if err == nil || !strings.Contains( err.Error() , "secret.key" ) { t.Fatal( err ) }
}

func TestASecondHostIsRefused( t *testing.T ) {
	_ , dir , keys := openTest( t )
	_ , err := OpenHost( dir , keys )
	if err == nil || !strings.Contains( err.Error() , "another host" ) { t.Fatal( err ) }
}

// A record copied to another place inside the file must not open there.
func TestAMovedRecordDoesNotOpen( t *testing.T ) {
	database , _ , _ := openTest( t )
	check( t , database.Update( func( tx *Tx ) error { return tx.Put( People , []byte( "a" ) , record{ "Sam" } ) } ) )
	check( t , database.file.Update( func( tx *bbolt.Tx ) error {
		sealed := bytes.Clone( tx.Bucket( []byte( People ) ).Get( []byte( "a" ) ) )
		return errors.Join( tx.Bucket( []byte( People ) ).Put( []byte( "b" ) , sealed ) , tx.Bucket( []byte( Accounts ) ).Put( []byte( "a" ) , sealed ) )
	} ) )
	check( t , database.View( func( tx *Tx ) ( err error ) {
		if _ , err := tx.Get( People , []byte( "b" ) , &record{} ); !errors.Is( err , encryption.ErrCannotOpen ) { t.Error( err ) }
		if _ , err := tx.Get( Accounts , []byte( "a" ) , &record{} ); !errors.Is( err , encryption.ErrCannotOpen ) { t.Error( err ) }
		return
	} ) )
}

// What a copy of the disk shows. The marker goes through every way of writing.
func TestTheFilesShowNoText( t *testing.T ) {
	const marker = "markertext"
	host , dir , keys := openTest( t )
	instance , collection , doc := encryption.NewUUID() , encryption.NewUUID() , encryption.NewUUID()
	instance_keys := keys.Instance( instance )
	database , err := OpenInstance( dir , instance , instance_keys )
	check( t , err )
	defer database.Close()
	check( t , host.Update( func( tx *Tx ) error { return tx.Put( People , doc[ : ] , record{ marker } ) } ) )

	key , place := encryption.NewDocKey() , Place( collection[ : ] , doc[ : ] )
	body := []byte( `{"title":"` + strings.Repeat( marker , 100 ) + `"}` )
	check( t , database.Update( func( tx *Tx ) error {
		return errors.Join(
			tx.PutBody( place , encryption.SealBody( key , doc , 1 , body ) ),
			tx.Put( DocMeta , place , map[string]any{ "id": marker , "key": encryption.WrapDocKey( instance_keys.DocKeys , doc , key ) } ),
			tx.Put( DocIDs , Place( collection[ : ] , encryption.HashDocID( instance_keys.DocIDs , marker ) ) , doc ),
		)
	} ) )
	check( t , database.View( func( tx *Tx ) ( err error ) {
		found := encryption.UUID{}
		if _ , err = tx.Get( DocIDs , Place( collection[ : ] , encryption.HashDocID( instance_keys.DocIDs , marker ) ) , &found ); err != nil { return }
		opened , err := encryption.OpenBody( key , found , 1 , tx.Body( place ) )
		if !bytes.Equal( opened , body ) { t.Error( "the body did not come back" ) }
		if tx.Body( []byte( "none" ) ) != nil { t.Error( "a body from nowhere" ) }
		return
	} ) )

	files := 0
	check( t , filepath.WalkDir( dir , func( path string , entry io.DirEntry , walk_err error ) ( err error ) {
		if walk_err != nil { return walk_err }
		info , err := entry.Info()
		if err != nil { return }
		if path != dir && info.Mode().Perm() & 0o077 != 0 { t.Errorf( "%s can be read by others: %v" , path , info.Mode() ) }
		if entry.IsDir() { return }
		raw , err := os.ReadFile( path )
		files++
		if !bytes.Contains( raw , []byte( "doc_meta" ) ) && !bytes.Contains( raw , []byte( "people" ) ) { t.Errorf( "%s was not read right" , path ) }
		if bytes.Contains( raw , []byte( marker ) ) { t.Errorf( "%s shows the text" , path ) }
		return
	} ) )
	if files != 2 { t.Fatal( files ) }
}
