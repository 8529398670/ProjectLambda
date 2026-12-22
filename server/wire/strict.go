package wire

import (
	bytes "bytes"
	json "encoding/json"
	strconv "strconv"
	utf16 "unicode/utf16"
	utf8 "unicode/utf8"
)

// CheckJSON refuses what Go's decoder would change without a word: it keeps the
// last of two equal keys and repairs broken text. Two programs could then read
// the same bytes differently. problem is empty for JSON that has neither.
func CheckJSON( raw []byte ) ( problem string ) {
	switch {
	case !utf8.Valid( raw ):
		problem = "The request is not valid UTF-8."
	case !json.Valid( raw ):
		problem = "The request is not one valid JSON object."
	case !pairedSurrogates( raw ):
		problem = "The request has half of a character in it."
	case repeatedKey( raw ):
		problem = "The request has the same key twice in one object."
	}
	return
}

// pairedSurrogates looks for \ud800 to \udfff escapes that are not a pair. The
// text is valid JSON, so a backslash only appears inside a string, with a whole
// escape after it.
func pairedSurrogates( raw []byte ) ( result bool ) {
	unit := func( at int ) ( value rune ) {
		if at + 6 > len( raw ) || raw[ at ] != '\\' || raw[ at + 1 ] != 'u' { return }
		number , _ := strconv.ParseUint( string( raw[ at + 2:at + 6 ] ) , 16 , 16 )
		value = rune( number )
		return
	}
	for at := 0; at < len( raw ); at++ {
		if raw[ at ] != '\\' { continue }
		first := unit( at )
		if !utf16.IsSurrogate( first ) {
			at++
			continue
		}
		if utf16.DecodeRune( first , unit( at + 6 ) ) == utf8.RuneError { return }
		at += 11
	}
	result = true
	return
}

// repeatedKey looks for one at any depth. Keys are compared as they are read,
// so "a" and "\u0061" are the same.
func repeatedKey( raw []byte ) ( result bool ) {
	decoder := json.NewDecoder( bytes.NewReader( raw ) )
	decoder.UseNumber()
	// One entry for each open object or list. A list has no keys.
	type level struct {
		keys    map[string]bool
		in_value bool
	}
	open := []*level{}
	for {
		token , err := decoder.Token()
		if err != nil { return } // the end: the text is known to be valid
		var top *level
		if len( open ) > 0 { top = open[ len( open ) - 1 ] }

		if key , is_text := token.( string ); is_text && top != nil && top.keys != nil && !top.in_value {
			if top.keys[ key ] {
				result = true
				return
			}
			top.keys[ key ] = true
			top.in_value = true
			continue
		}
		switch token {
		case json.Delim( '}' ) , json.Delim( ']' ):
			open = open[ :len( open ) - 1 ]
			continue
		}
		// Whatever else it is, it is the value of the open key.
		if top != nil { top.in_value = false }
		switch token {
		case json.Delim( '{' ):
			open = append( open , &level{ keys: map[string]bool{} } )
		case json.Delim( '[' ):
			open = append( open , &level{} )
		}
	}
}
