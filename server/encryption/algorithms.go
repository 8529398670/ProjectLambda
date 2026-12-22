package encryption

// Everything sealed starts with one of these bytes. This is the only list of
// them. An ID is never used again for something else, and 0x00 is never used,
// so an empty or zeroed value can never open.
const (
	// algorithmXChaCha is XChaCha20-Poly1305: 24 random bytes of nonce, then
	// the ciphertext with its 16-byte tag.
	algorithmXChaCha byte = 0x01
	// 0x02 is reserved for the hybrid sealed box: X-Wing, then
	// XChaCha20-Poly1305.
)
