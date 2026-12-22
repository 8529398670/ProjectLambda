package config

import (
	fmt "fmt"
	math "math"
	strconv "strconv"
	strings "strings"
	time "time"
)

// unit is one ending a value can have, and what it multiplies by.
type unit struct {
	name  string
	times int64
}

// Longer names first, so "MB" is not read as "B".
var sizeUnits = []unit{ { "KB" , 1000 } , { "MB" , 1000 * 1000 } , { "GB" , 1000 * 1000 * 1000 } , { "B" , 1 } }

var timeUnits = []unit{
	{ "s" , int64( time.Second ) },
	{ "m" , int64( time.Minute ) },
	{ "h" , int64( time.Hour ) },
	{ "d" , int64( 24 * time.Hour ) },
}

// parseSize reads a size such as 1MB into bytes.
func parseSize( text string ) ( bytes int64 , err error ) {
	bytes , err = parseUnits( text , sizeUnits )
	if err != nil { err = fmt.Errorf( "must be a size such as 500KB, 1MB or 2GB, not %q" , text ) }
	return
}

// parseTime reads a time such as 30m.
func parseTime( text string ) ( result time.Duration , err error ) {
	value , err := parseUnits( text , timeUnits )
	if err != nil {
		err = fmt.Errorf( "must be a time such as 30s, 30m, 12h or 7d, not %q" , text )
		return
	}
	result = time.Duration( value )
	return
}

// parseUnits reads a whole number followed by one of the units.
func parseUnits( text string , units []unit ) ( value int64 , err error ) {
	err = strconv.ErrSyntax
	for _ , candidate := range units {
		digits , found := strings.CutSuffix( text , candidate.name )
		if !found { continue }
		// ParseUint takes no sign, so "+5m" and "-5m" are refused here.
		number , parse_err := strconv.ParseUint( digits , 10 , 63 )
		if parse_err != nil { return }
		if int64( number ) > math.MaxInt64 / candidate.times { return }
		value , err = int64( number ) * candidate.times , nil
		return
	}
	return
}
