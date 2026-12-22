package encryption

import (
	subtle "crypto/subtle"

	blake2b "golang.org/x/crypto/blake2b"
)

// HashSecret is what the host keeps of a secret it gave out. The secrets are 32
// random bytes, so there is nothing to guess and a slow hash would add nothing.
func HashSecret( secret []byte ) ( hash []byte ) {
	sum := blake2b.Sum256( secret )
	hash = sum[ : ]
	return
}

// SecretMatches compares in constant time, so an answer's timing says nothing
// about how much of a secret was right.
func SecretMatches( secret []byte , hash []byte ) ( result bool ) {
	result = subtle.ConstantTimeCompare( HashSecret( secret ) , hash ) == 1
	return
}

// HashDocID hides a doc's ID in the index, where it can still be looked up.
func HashDocID( key DocIDKey , id string ) ( hash []byte ) {
	hash = keyedHash( key.key , []byte( id ) )
	return
}
