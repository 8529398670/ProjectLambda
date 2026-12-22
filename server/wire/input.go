package wire

import (
	json "encoding/json"
	reflect "reflect"
	strings "strings"
)

// readInput fills a struct from a verb's input. Each field has a tag such as
// `input:"id"`, or `input:"id,required"`. A key counts only if it is written
// exactly like that, and keys that no field names are ignored.
//
// A null is the same as leaving the key out, except for a json.RawMessage,
// which takes any value as it was sent.
func readInput( raw json.RawMessage , into any ) ( failure *Error ) {
	values := map[string]json.RawMessage{}
	if err := json.Unmarshal( raw , &values ); err != nil {
		failure = BadRequest( "input must be an object." )
		return
	}
	target := reflect.ValueOf( into ).Elem()
	for index := range target.NumField() {
		name , required := inputName( target.Type().Field( index ) )
		value , found := values[ name ]
		field := target.Field( index )
		if _ , takes_null := field.Interface().( json.RawMessage ); found && !takes_null && string( value ) == "null" { found = false }
		if !found {
			if required {
				failure = BadInput( name , name + " is missing." )
				return
			}
			continue
		}
		if err := json.Unmarshal( value , field.Addr().Interface() ); err != nil {
			failure = BadInput( name , name + " must be " + kindText( field.Type() ) + "." )
			return
		}
	}
	return
}

func inputName( field reflect.StructField ) ( name string , required bool ) {
	name , rest , _ := strings.Cut( field.Tag.Get( "input" ) , "," )
	required = rest == "required"
	return
}

// checkInputType stops the host at its start if a verb's input is declared
// wrong, and not at the first call.
func checkInputType( kind reflect.Type ) {
	if kind.Kind() != reflect.Struct { panic( "wire: an input must be a struct, not " + kind.String() ) }
	for index := range kind.NumField() {
		field := kind.Field( index )
		if name , _ := inputName( field ); name == "" || !field.IsExported() { panic( "wire: " + kind.String() + "." + field.Name + " needs an input tag" ) }
	}
}

func kindText( kind reflect.Type ) ( text string ) {
	switch kind.Kind() {
	case reflect.Pointer:
		text = kindText( kind.Elem() )
	case reflect.String:
		text = "a text"
	case reflect.Bool:
		text = "true or false"
	case reflect.Int , reflect.Int64 , reflect.Uint64:
		text = "a whole number"
	case reflect.Slice:
		text = "a list of the right kind"
	case reflect.Map , reflect.Struct:
		text = "an object"
	default:
		text = "of another kind"
	}
	return
}
