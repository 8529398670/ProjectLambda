package config

import (
	hex "encoding/hex"
	errors "errors"
	fmt "fmt"
	fs "io/fs"
	os "os"
	filepath "path/filepath"
	strings "strings"

	encryption "projectlambda/server/encryption"
)

// LoadSecret reads secret.key, and makes it on the first start.
//
// It never makes a new one beside a database that exists: a new key cannot
// open it, and a start that seemed to work would hide that the key is lost.
func LoadSecret( settings *Settings ) ( key encryption.Key , created bool , err error ) {
	raw , err := os.ReadFile( settings.SecretFile )
	if errors.Is( err , fs.ErrNotExist ) {
		database := filepath.Join( settings.DataDir , "host.db" )
		if _ , stat_err := os.Stat( database ); stat_err == nil {
			err = fmt.Errorf( "%s is missing, but %s exists, and only that key can open it. Put the key back from a backup" , settings.SecretFile , database )
			return
		}
		key = encryption.Key( encryption.RandomBytes( encryption.KeySize ) )
		err = writeNew( settings.SecretFile , []byte( hex.EncodeToString( key[ : ] ) + "\n" ) )
		created = err == nil
		return
	}
	if err != nil { return }
	decoded , decode_err := hex.DecodeString( strings.TrimSpace( string( raw ) ) )
	if decode_err != nil || len( decoded ) != encryption.KeySize {
		err = fmt.Errorf( "%s must hold %d hex characters and nothing else" , settings.SecretFile , 2 * encryption.KeySize )
		return
	}
	key = encryption.Key( decoded )
	return
}

// writeNew writes a file only this account can read, whole or not at all, and
// never over one that is there.
func writeNew( path string , content []byte ) ( err error ) {
	// CreateTemp makes the file with mode 0600.
	file , err := os.CreateTemp( filepath.Dir( path ) , ".new-*.tmp" )
	if err != nil { return }
	defer os.Remove( file.Name() )
	_ , err = file.Write( content )
	if err == nil { err = file.Sync() }
	err = errors.Join( err , file.Close() )
	if err != nil { return }
	// Unlike a rename, a link fails if the name is taken.
	err = os.Link( file.Name() , path )
	return
}
