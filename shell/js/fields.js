// What each verb does to the fields of a doc that the host cannot open. The rules are
// those of src/docs/fields.rs, and tests/alike/fields.json checks both.
//
// Everything here takes values that read made, and never changes one it was given.
const Fields = {
	// Of a doc in a list, in characters.
	LONGEST_NAME: 100,

	// How deep objects and lists can be inside each other, with the doc as the first.
	deepest: 100,

	// How many fields a caller can choose.
	mostChosen: 500,

	// The largest power of ten that is worked out, on either side.
	mostPower: 1e15,

	notHeld: "This number has more digits than can be added to.",

	// read reads JSON and keeps the digits of each number. JSON.stringify writes a
	// number as it was, also one that JavaScript would change.
	read( text ) {
		return JSON.parse( text , ( name , value , { source } ) => {
			if ( !name.isWellFormed() || typeof value === "string" && !value.isWellFormed() ) throw new SyntaxError( "It has half of a character in it." );
			return typeof value === "number" && String( value ) !== source ? JSON.rawJSON( source ) : value;
		} );
	},

	// nameOf gives what a doc is called in a list: the field that its collection says, or one
	// that is usually the name, or the first text in it.
	nameOf( data , field ) {
		const isName = ( value ) => typeof value === "string" && value.trim() !== "";
		const own = field && this.get( data , this.path( field , "name_field" ) , "name_field" )?.value;
		const first = ( value ) => {
			if ( isName( value ) ) return value;
			// The host has the names in this order.
			const inside = Array.isArray( value ) ? value : this.isObject( value ) ? Object.keys( value ).sort( this.compareTexts ).map( ( name ) => value[ name ] ) : [];
			for ( const one of inside ) {
				const found = first( one );
				if ( found ) return found;
			}
			return "";
		};
		const name = [ own , data.title , data.name , data.text ].find( isName ) ?? first( data );
		const line = [ ...name.trim().split( "\n" )[ 0 ].trimEnd() ];
		return line.length > this.LONGEST_NAME ? line.slice( 0 , this.LONGEST_NAME ).join( "" ).trimEnd() + "…" : line.join( "" );
	},

	// change gives the new data of a doc, and in more what the verb answers besides the
	// usual.
	change( verb , input , data ) {
		const changed = this.apply( verb , input , data );
		const from = { "docs.create": "data" , "docs.replace": "data" , "docs.add_to_list": "items" }[ verb ];
		this.checkDepth( changed.data , from ?? "fields" );
		return { more: {} , ...changed };
	},

	apply( verb , input , data ) {
		switch ( verb ) {
			case "docs.create":
			case "docs.replace":
				return { data: this.object( input , "data" ) };
			case "docs.set": {
				const fields = Object.entries( this.object( input , "fields" ) ).map( ( [ path , value ] ) => [ this.path( path , "fields" ) , value ] );
				this.checkApart( fields.map( ( [ path ] ) => path ) );
				return { data: fields.reduce( ( data , [ path , value ] ) => this.set( data , path , value , "fields" ) , data ) };
			}
			case "docs.remove":
				return { data: this.paths( this.list( input , "fields" ) ).reduce( ( data , path ) => this.remove( data , path ) , data ) };
			case "docs.delete":
				return { data: {} };
			case "docs.add_to_number": {
				const [ path , by ] = [ this.field( input ) , input.by ];
				if ( !this.isNumber( by ) ) throw this.wrong( "by" , "by must be a number." );
				if ( !this.isHeld( by ) ) throw this.wrong( "by" , this.notHeld );
				const old = this.get( data , path , "field" ) ?? { value: 0 };
				if ( !this.isNumber( old.value ) ) throw this.wrong( "field" , `The field ${this.show( path )} is not a number.` );
				if ( !this.isHeld( old.value ) ) throw this.wrong( "field" , this.notHeld );
				const sum = Number( this.digits( old.value ) ) + Number( this.digits( by ) );
				if ( !Number.isFinite( sum ) ) throw this.wrong( "by" , "The sum would be too large." );
				// JSON has only one zero.
				const value = sum === 0 ? 0 : sum;
				return { data: this.set( data , path , value , "field" ) , more: { value } };
			}
			case "docs.add_to_list": {
				const [ path , items ] = [ this.field( input ) , this.items( input ) ];
				const skips = input.skip_present ?? false;
				if ( typeof skips !== "boolean" ) throw this.wrong( "skip_present" , "skip_present must be true or false." );
				const list = [ ...this.listAt( data , path ) ?? [] ];
				const present = new Set( skips ? list.map( ( item ) => this.plain( item ) ) : [] );
				for ( const item of items ) {
					if ( skips ) {
						const plain = this.plain( item );
						if ( present.has( plain ) ) continue;
						present.add( plain );
					}
					list.push( item );
				}
				return { data: this.set( data , path , list , "field" ) };
			}
			case "docs.remove_from_list": {
				const [ path , items ] = [ this.field( input ) , this.items( input ) ];
				const list = this.listAt( data , path );
				if ( !list ) return { data , more: { removed: 0 } };
				const gone = new Set( items.map( ( item ) => this.plain( item ) ) );
				const left = list.filter( ( item ) => !gone.has( this.plain( item ) ) );
				return { data: this.set( data , path , left , "field" ) , more: { removed: list.length - left.length } };
			}
			default:
				throw new TypeError( `${verb} does not change one doc.` );
		}
	},

	// chosen reads which fields a caller wants of each doc. null is the whole doc.
	chosen( input ) {
		if ( ( input.fields ?? null ) === null ) return null;
		const fields = this.list( input , "fields" );
		if ( fields.length > this.mostChosen ) throw this.wrong( "fields" , `fields can have ${this.mostChosen} at most.` );
		return this.paths( fields );
	},

	// pick gives only the chosen fields, in their places. One that is not there is left
	// out.
	pick( data , chosen ) {
		if ( !chosen ) return data;
		return chosen.reduce( ( picked , path ) => {
			const found = this.get( data , path );
			return found ? this.set( picked , path , found.value , "fields" ) : picked;
		} , {} );
	},

	wrong( field , message ) {
		return new HostError( 400 , { code: "bad_input" , message , source: "host" , details: { field } } );
	},

	// The parts of an input. A null is the same as nothing.

	object( input , name ) {
		const value = input[ name ] ?? null;
		if ( value === null ) throw this.wrong( name , `${name} is missing.` );
		if ( !this.isObject( value ) ) throw this.wrong( name , `${name} must be an object.` );
		return value;
	},

	list( input , name ) {
		const value = input[ name ] ?? null;
		if ( value === null ) throw this.wrong( name , `${name} is missing.` );
		if ( !Array.isArray( value ) ) throw this.wrong( name , `${name} must be a list.` );
		return value;
	},

	items( input ) {
		const items = this.list( input , "items" );
		this.checkDepth( items , "items" );
		return items;
	},

	field( input ) {
		const field = input.field ?? null;
		if ( field === null ) throw this.wrong( "field" , "field is missing." );
		if ( typeof field !== "string" ) throw this.wrong( "field" , "field must be a text." );
		return this.path( field , "field" );
	},

	paths( list ) {
		if ( list.some( ( path ) => typeof path !== "string" ) ) throw this.wrong( "fields" , "fields must be a list of texts." );
		const paths = list.map( ( path ) => this.path( path , "fields" ) );
		this.checkApart( paths );
		return paths;
	},

	// Paths. Each is the list of names to follow from the top of a doc.

	// path reads one. If it starts with a slash it is a JSON Pointer, and any other is
	// the name of a field at the top. from is the part of the input it came from.
	path( text , from ) {
		if ( !text.startsWith( "/" ) ) return [ text ];
		const names = text.slice( 1 ).split( "/" );
		if ( names.length >= this.deepest ) throw this.wrong( from , "A path has too many names in it." );
		if ( /~(?![01])/.test( text ) ) throw this.wrong( from , `In the path ${text}, a ~ needs a 0 or 1 after it.` );
		return names.map( ( name ) => name.replace( /~[01]/g , ( sign ) => sign === "~1" ? "/" : "~" ) );
	},

	show( path ) {
		return path.map( ( name ) => `/${name.replaceAll( "~" , "~0" ).replaceAll( "/" , "~1" )}` ).join( "" );
	},

	// checkApart refuses paths of which one is the same as another or inside it.
	checkApart( paths ) {
		const top = new Map();
		for ( const path of paths ) {
			let names = top;
			path.forEach( ( name , at ) => {
				const isLast = at === path.length - 1;
				const found = names.get( name );
				// null is where an earlier path ends.
				if ( found === null || isLast && found ) throw this.wrong( "fields" , `The path ${this.show( path )} overlaps with another one.` );
				if ( !found ) names.set( name , isLast ? null : new Map() );
				names = names.get( name );
			} );
		}
	},

	// get finds a field and gives { value }, or null if it is not there. from is left out
	// if something on the way that is not an object is no error.
	get( data , path , from ) {
		let value = data;
		for ( const name of path ) {
			if ( !this.isObject( value ) ) {
				if ( from ) throw this.blocked( path , from );
				return null;
			}
			if ( !Object.hasOwn( value , name ) ) return null;
			value = value[ name ];
		}
		return { value };
	},

	// set gives a copy with the field written, and with the objects on the way that were
	// not there.
	set( data , path , value , from ) {
		const write = ( object , at ) => {
			if ( at === path.length ) return value;
			if ( !this.isObject( object ) ) throw this.blocked( path , from );
			const name = path[ at ];
			const inside = write( Object.hasOwn( object , name ) ? object[ name ] : {} , at + 1 );
			// A plain assignment to __proto__ would make no field.
			return Object.defineProperty( { ...object } , name , { value: inside , writable: true , enumerable: true , configurable: true } );
		};
		return write( data , 0 );
	},

	// remove gives a copy without the field. It is no error if there is none.
	remove( data , path ) {
		if ( !this.get( data , path , "fields" ) ) return data;
		const [ parents , last ] = [ path.slice( 0 , -1 ) , path.at( -1 ) ];
		const parent = { ...this.get( data , parents ).value };
		delete parent[ last ];
		return this.set( data , parents , parent , "fields" );
	},

	blocked( path , from ) {
		return this.wrong( from , `The path ${this.show( path )} goes through something that is not an object.` );
	},

	listAt( data , path ) {
		const found = this.get( data , path , "field" );
		if ( found && !Array.isArray( found.value ) ) throw this.wrong( "field" , `The field ${this.show( path )} is not a list.` );
		return found?.value;
	},

	// Values.

	isObject( value ) {
		return typeof value === "object" && value !== null && !Array.isArray( value ) && !JSON.isRawJSON( value );
	},

	// read makes raw JSON of nothing but numbers.
	isNumber( value ) {
		return typeof value === "number" && Number.isFinite( value ) || JSON.isRawJSON( value );
	},

	digits( number ) {
		return typeof number === "number" ? String( number ) : number.rawJSON;
	},

	// isHeld says whether JavaScript writes a number with the same value again.
	isHeld( number ) {
		if ( typeof number === "number" ) return true;
		const value = Number( number.rawJSON );
		return Number.isFinite( value ) && this.plainNumber( String( value ) ) === this.plainNumber( number.rawJSON );
	},

	checkDepth( value , field ) {
		const isDeeper = ( value , most ) => {
			const inside = Array.isArray( value ) ? value : this.isObject( value ) ? Object.values( value ) : null;
			return inside !== null && ( most === 0 || inside.some( ( one ) => isDeeper( one , most - 1 ) ) );
		};
		if ( isDeeper( value , this.deepest ) ) throw this.wrong( field , `A doc can be nested ${this.deepest} deep at most.` );
	},

	// plain writes a value so that two equal ones become the same text. Numbers are equal
	// by their value, objects in any order of their names, and lists only in the same
	// order.
	plain( value ) {
		if ( this.isNumber( value ) ) return this.plainNumber( this.digits( value ) );
		if ( Array.isArray( value ) ) return `[${value.map( ( item ) => this.plain( item ) ).join( "," )}]`;
		if ( !this.isObject( value ) ) return JSON.stringify( value );
		return `{${Object.keys( value ).sort( this.compareTexts ).map( ( name ) => `${JSON.stringify( name )}:${this.plain( value[ name ] )}` ).join( "," )}}`;
	},

	// One with a power of ten beyond mostPower stays as it is.
	plainNumber( text ) {
		const [ , minus , whole , part = "" , power = "0" ] = /^(-?)(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/.exec( text );
		const digits = ( whole + part ).replace( /^0+/ , "" );
		const short = this.withoutZeros( digits );
		if ( short === "" ) return "0";
		if ( Math.abs( Number( power ) ) >= this.mostPower ) return text;
		return `${minus}${short}e${Number( power ) + digits.length - short.length - part.length}`;
	},

	// withoutZeros takes off the zeros at the end. A pattern for them would start again at
	// each zero.
	withoutZeros( digits ) {
		let end = digits.length;
		while ( digits[ end - 1 ] === "0" ) end--;
		return digits.slice( 0 , end );
	},

	// compareTexts goes by code point, as the host does. JavaScript's own order puts the
	// halves of large code points before some smaller ones.
	compareTexts( one , other ) {
		const length = Math.min( one.length , other.length );
		for ( let at = 0; at < length; at++ ) {
			const [ unit , otherUnit ] = [ one.charCodeAt( at ) , other.charCodeAt( at ) ];
			if ( unit === otherUnit ) continue;
			const isHalf = ( unit ) => unit >= 0xd800 && unit <= 0xdfff;
			return isHalf( unit ) === isHalf( otherUnit ) ? unit - otherUnit : isHalf( unit ) ? 1 : -1;
		}
		return one.length - other.length;
	},
};
