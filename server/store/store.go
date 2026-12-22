// Package store keeps the host's databases. Every value in them is sealed for
// its own place, so a copied file shows only bucket names and UUIDs.
package store

import (
	bytes "bytes"
	json "encoding/json"
	errors "errors"
	fmt "fmt"
	os "os"
	filepath "path/filepath"
	time "time"

	bbolt "go.etcd.io/bbolt"
	bbolt_errors "go.etcd.io/bbolt/errors"

	encryption "projectlambda/server/encryption"
)

// Bucket is one group of records in a database.
type Bucket string

// The buckets of host.db.
const (
	People    Bucket = "people"
	Accounts  Bucket = "accounts"
	Instances Bucket = "instances"
	Sessions  Bucket = "sessions"
	Links     Bucket = "links"
	Apps      Bucket = "apps"
	Pieces    Bucket = "pieces"
)

// The buckets of an instance's database.
const (
	Collections Bucket = "collections"
	DocMeta     Bucket = "doc_meta"
	// DocBody holds bodies that are sealed with the key of their own doc.
	DocBody Bucket = "doc_body"
	DocIDs  Bucket = "doc_ids"
)

var hostBuckets = []Bucket{ People , Accounts , Instances , Sessions , Links , Apps , Pieces }
var instanceBuckets = []Bucket{ Collections , DocMeta , DocBody , DocIDs }

// HostFile is the host's own database in the data folder.
const HostFile = "host.db"

// Database is one open file. Only one process can have it open.
type Database struct {
	file *bbolt.DB
	key  encryption.RecordKey
}

// OpenHost opens the host's own database, and makes it if there is none.
func OpenHost( data_dir string , keys encryption.HostKeys ) ( database *Database , err error ) {
	database , err = open( filepath.Join( data_dir , HostFile ) , keys.Records , hostBuckets )
	return
}

// OpenInstance opens the database of one instance, and makes it if there is
// none.
func OpenInstance( data_dir string , id encryption.UUID , keys encryption.InstanceKeys ) ( database *Database , err error ) {
	database , err = open( filepath.Join( InstanceDir( data_dir , id ) , "instance.db" ) , keys.Records , instanceBuckets )
	return
}

// InstanceDir is the folder of one instance.
func InstanceDir( data_dir string , id encryption.UUID ) ( path string ) {
	path = filepath.Join( data_dir , "instances" , id.String() )
	return
}

func open( path string , key encryption.RecordKey , buckets []Bucket ) ( database *Database , err error ) {
	if err = os.MkdirAll( filepath.Dir( path ) , 0o700 ); err != nil { return }
	file , err := bbolt.Open( path , 0o600 , &bbolt.Options{ Timeout: 2 * time.Second } )
	if errors.Is( err , bbolt_errors.ErrTimeout ) { err = errors.New( "another host is already using it" ) }
	if err != nil {
		err = fmt.Errorf( "%s: %w" , path , err )
		return
	}
	opened := &Database{ file: file , key: key }
	err = file.Update( func( tx *bbolt.Tx ) ( err error ) {
		for _ , bucket := range buckets {
			if _ , err = tx.CreateBucketIfNotExists( []byte( bucket ) ); err != nil { return }
		}
		return
	} )
	if err == nil { err = opened.checkKey() }
	if err != nil {
		err = errors.Join( fmt.Errorf( "%s: %w" , path , err ) , file.Close() )
		return
	}
	database = opened
	return
}

// checkKey opens one record, so that a wrong secret.key stops the start and not
// the first person who signs in.
func ( database *Database ) checkKey() ( err error ) {
	err = database.file.View( func( tx *bbolt.Tx ) ( err error ) {
		err = tx.ForEach( func( name []byte , bucket *bbolt.Bucket ) ( err error ) {
			if Bucket( name ) == DocBody { return }
			place , sealed := bucket.Cursor().First()
			if place == nil { return }
			if _ , open_err := encryption.OpenRecord( database.key , string( name ) , place , sealed ); open_err != nil {
				err = errors.New( "this secret.key does not open it. Put back the secret.key it was made with" )
			}
			return
		} )
		return
	} )
	return
}

func ( database *Database ) Close() ( err error ) {
	err = database.file.Close()
	return
}

// Tx is one transaction. Everything done in it happens, or nothing.
type Tx struct {
	tx  *bbolt.Tx
	key encryption.RecordKey
}

// View reads. What it sees does not change while it runs.
func ( database *Database ) View( work func( tx *Tx ) error ) ( err error ) {
	err = database.file.View( func( tx *bbolt.Tx ) error { return work( &Tx{ tx: tx , key: database.key } ) } )
	return
}

// Update reads and writes. Only one runs at a time, so what it read is still
// true when it writes. An error undoes all of it.
func ( database *Database ) Update( work func( tx *Tx ) error ) ( err error ) {
	err = database.file.Update( func( tx *bbolt.Tx ) error { return work( &Tx{ tx: tx , key: database.key } ) } )
	return
}

func ( tx *Tx ) bucket( name Bucket ) ( bucket *bbolt.Bucket ) {
	bucket = tx.tx.Bucket( []byte( name ) )
	if bucket == nil { panic( "store: this database has no bucket " + string( name ) ) }
	return
}

// Get reads a record into value. found is false if there is none.
func ( tx *Tx ) Get( bucket Bucket , place []byte , value any ) ( found bool , err error ) {
	sealed := tx.bucket( bucket ).Get( place )
	if sealed == nil { return }
	found = true
	err = tx.read( bucket , place , sealed , value )
	return
}

func ( tx *Tx ) read( bucket Bucket , place []byte , sealed []byte , value any ) ( err error ) {
	raw , err := encryption.OpenRecord( tx.key , string( bucket ) , place , sealed )
	if err == nil { err = json.Unmarshal( raw , value ) }
	if err != nil { err = fmt.Errorf( "a record in %s: %w" , bucket , err ) }
	return
}

// Put writes a record.
func ( tx *Tx ) Put( bucket Bucket , place []byte , value any ) ( err error ) {
	raw , err := json.Marshal( value )
	if err != nil { return }
	err = tx.bucket( bucket ).Put( place , encryption.SealRecord( tx.key , string( bucket ) , place , raw ) )
	return
}

// Delete removes a record, or a body. It is no error if there is none.
func ( tx *Tx ) Delete( bucket Bucket , place []byte ) ( err error ) {
	err = tx.bucket( bucket ).Delete( place )
	return
}

// Each goes through the records whose place starts with prefix and comes after
// after, in order, until visit says to stop. Both can be nil. visit must not
// write to the same bucket.
func ( tx *Tx ) Each( bucket Bucket , prefix []byte , after []byte , visit func( place []byte , read func( value any ) error ) ( more bool , err error ) ) ( err error ) {
	cursor := tx.bucket( bucket ).Cursor()
	start := prefix
	if bytes.Compare( after , start ) > 0 { start = after }
	place , sealed := cursor.Seek( start )
	if after != nil && bytes.Equal( place , after ) { place , sealed = cursor.Next() }
	for more := true; more && place != nil && bytes.HasPrefix( place , prefix ); place , sealed = cursor.Next() {
		more , err = visit( bytes.Clone( place ) , func( value any ) error { return tx.read( bucket , place , sealed , value ) } )
		if err != nil { return }
	}
	return
}

// Body reads a doc's body as it was sealed with the doc's own key, or nil if
// there is none.
func ( tx *Tx ) Body( place []byte ) ( sealed []byte ) {
	// What bbolt gives is only valid inside the transaction.
	sealed = bytes.Clone( tx.bucket( DocBody ).Get( place ) )
	return
}

// PutBody writes a body that is already sealed with the doc's own key.
func ( tx *Tx ) PutBody( place []byte , sealed []byte ) ( err error ) {
	err = tx.bucket( DocBody ).Put( place , sealed )
	return
}

// Place joins IDs into the place of a record, such as a collection's and a
// doc's.
func Place( parts ...[]byte ) ( place []byte ) {
	place = bytes.Join( parts , nil )
	return
}
