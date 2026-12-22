// Package encryption is the only package that imports crypto. Everything the
// host seals, hashes or draws at random goes through it, so there is one place
// to read when checking how that is done.
package encryption

import (
	rand "crypto/rand"
)

// KeySize is the size of every key, in bytes.
const KeySize = 32

// RandomBytes draws size bytes from the system. It cannot fail: Go stops the
// process if the system has no randomness to give.
func RandomBytes( size int ) ( result []byte ) {
	result = make( []byte , size )
	rand.Read( result )
	return
}
