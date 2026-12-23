// What docs.query finds among docs that the host cannot open, and in which order. The
// rules are those of src/query, and tests/alike/query.json checks both.
//
// Docs are { uuid , data }, and everything in them was made by Fields.read.
const Query = {
	most: 500,
	usual: 100,
	mostSorts: 10,
	mostConditions: 100,
	deepest: 10,
	mostGroups: 1000,
	mostGroupFields: 5,
	mostValues: 20,
	// In bytes, of where, search, sort and totals each.
	mostAsked: 50_000,
	mostCursor: 2_000_000,

	// Scripts that are written without spaces. Each letter of theirs is a word.
	word: /[[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]&&[\p{L}\p{N}]]|[[\p{L}\p{N}]--[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]]+/gv,

	// A plain day, or a moment as in RFC 3339, which can leave out the seconds.
	date: /^(\d{4}-\d{2}-\d{2})(?:T([01]\d|2[0-3]):([0-5]\d)(?::([0-5]\d)(?:\.\d+)?)?(?:Z|([+-])([01]\d|2[0-3]):([0-5]\d)))?$/,

	// The words of texts, by the data they are in. Data is never changed, only replaced.
	known: new WeakMap(),

	// read checks an input. usual are the paths to search if it names none.
	read( input , usual ) {
		for ( const name of [ "where" , "search" , "sort" , "totals" ] ) {
			if ( ( input[ name ] ?? null ) !== null && Crypt.utf8( Fields.plain( input[ name ] ) ).length > this.mostAsked ) throw Fields.wrong( name , `${name} is too long.` );
		}
		const given = ( name , read ) => ( input[ name ] ?? null ) === null ? null : read( input[ name ] );
		// Every field that it looks at.
		const fields = [];
		const condition = given( "where" , ( where ) => this.readCondition( where , 0 , { count: 0 } , fields ) );
		const search = given( "search" , () => this.readSearch( Fields.object( input , "search" ) , usual , fields ) );
		const sort = given( "sort" , () => this.readSort( Fields.list( input , "sort" ) , fields ) ) ?? [];
		const totals = given( "totals" , () => this.readTotals( Fields.object( input , "totals" ) , fields ) );
		const limit = input.limit ?? this.usual;
		if ( !Number.isInteger( limit ) || limit < 1 || limit > this.most ) throw Fields.wrong( "limit" , `limit can be 1 to ${this.most}.` );
		const [ collection , where , searched , sorted ] = [ "collection" , "where" , "search" , "sort" ].map( ( name ) => input[ name ] ?? null );
		// It stands for everything that decides which docs come in which order.
		const hash = Crypt.hashText( Fields.plain( { collection , where , search: searched , sort: sorted } ) );
		const cursor = input.cursor ?? "";
		if ( typeof cursor !== "string" ) throw Fields.wrong( "cursor" , "cursor must be a text." );
		const after = cursor === "" ? null : this.readCursor( cursor , hash , sort.length );
		const count = input.count ?? false;
		if ( typeof count !== "boolean" ) throw Fields.wrong( "count" , "count must be true or false." );
		return { condition , search , sort , limit , after , count , totals , hash , fields };
	},

	// run looks through docs. It gives one page of places, each with its doc, whether
	// there are more after it, and count and totals if they were asked for.
	run( query , docs ) {
		const found = docs.filter( ( { data } ) => ( !query.condition || query.condition( data ) ) && ( !query.search || query.search( data ) ) );
		// A sum can depend on the order.
		found.sort( ( one , other ) => this.compareTexts( one.uuid , other.uuid ) );
		const extras = {};
		if ( query.count ) extras.count = found.length;
		if ( query.totals ) extras.totals = this.total( query.totals , found );
		const places = found.map( ( doc ) => this.place( query , doc ) )
			.filter( ( place ) => !query.after || this.comparePlaces( query , place , query.after ) > 0 )
			.sort( ( one , other ) => this.comparePlaces( query , one , other ) );
		return { places: places.slice( 0 , query.limit ) , more: places.length > query.limit , extras };
	},

	place( query , doc ) {
		const values = query.sort.map( ( { path , ifMissing } ) => {
			const found = Fields.get( doc.data , path ) ?? ifMissing;
			return found && this.ranked( found.value );
		} );
		return { values , uuid: doc.uuid , doc };
	},

	// What is missing comes last, also in a descending sort. The UUID settles the rest.
	comparePlaces( query , one , other ) {
		for ( const [ at , { descending } ] of query.sort.entries() ) {
			const [ value , otherValue ] = [ one.values[ at ] , other.values[ at ] ];
			const order = value && otherValue ? this.compare( value , otherValue ) * ( descending ? -1 : 1 ) : ( value ? 0 : 1 ) - ( otherValue ? 0 : 1 );
			if ( order !== 0 ) return order;
		}
		return this.compareTexts( one.uuid , other.uuid );
	},

	// Cursors. Each is a place in the order, so it works for the host and the shell alike.

	cursor( query , { values , uuid } ) {
		const shown = values.map( ( value ) => value ? [ value.rank === 5 ? [] : value.value ] : [] );
		return Crypt.base64( Crypt.utf8( JSON.stringify( [ query.hash , uuid , shown ] ) ) );
	},

	readCursor( cursor , hash , count ) {
		const wrong = Fields.wrong( "cursor" , "That cursor is not one of this query." );
		if ( cursor.length > this.mostCursor ) throw wrong;
		let parts;
		try {
			parts = Fields.read( new TextDecoder( "utf-8" , { fatal: true } ).decode( Crypt.fromBase64( cursor ) ) );
		} catch {
			throw wrong;
		}
		const isGood = Array.isArray( parts ) && parts.length === 3 && parts[ 0 ] === hash
			&& typeof parts[ 1 ] === "string" && /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/.test( parts[ 1 ] )
			&& Array.isArray( parts[ 2 ] ) && parts[ 2 ].length === count
			&& parts[ 2 ].every( ( value ) => Array.isArray( value ) && value.length <= 1 );
		if ( !isGood ) throw wrong;
		return { uuid: parts[ 1 ] , values: parts[ 2 ].map( ( value ) => value.length === 0 ? null : this.ranked( value[ 0 ] ) ) };
	},

	// The parts of a query. An error names the key of the input that they are in.

	need( object , name , from ) {
		if ( !Object.hasOwn( object , name ) ) throw Fields.wrong( from , `${name} is missing.` );
		return object[ name ];
	},

	path( object , from , fields ) {
		const text = this.need( object , "field" , from );
		if ( typeof text !== "string" ) throw Fields.wrong( from , "field must be a text." );
		const path = Fields.path( text , from );
		fields.push( path );
		return path;
	},

	entries( object , name , from , most ) {
		const list = object[ name ] ?? [];
		if ( !Array.isArray( list ) ) throw Fields.wrong( from , `${name} must be a list.` );
		if ( list.length > most ) throw Fields.wrong( from , `${name} can have ${most} at most.` );
		if ( !list.every( ( one ) => Fields.isObject( one ) ) ) throw Fields.wrong( from , `${name} must be a list of objects.` );
		return list;
	},

	// ifMissing gives { value } like Fields.get, because the value can be null.
	ifMissing( object ) {
		return Object.hasOwn( object , "if_missing" ) ? { value: object.if_missing } : null;
	},

	readSort( list , fields ) {
		const wrong = ( message ) => Fields.wrong( "sort" , message );
		if ( list.length > this.mostSorts ) throw wrong( `sort can have ${this.mostSorts} fields at most.` );
		const sorts = list.map( ( one ) => {
			if ( !Fields.isObject( one ) ) throw wrong( "sort must be a list of objects." );
			const descending = one.descending ?? false;
			if ( typeof descending !== "boolean" ) throw wrong( "descending must be true or false." );
			return { path: this.path( one , "sort" , fields ) , descending , ifMissing: this.ifMissing( one ) };
		} );
		// A field that is there again says nothing new, and would make the cursor longer.
		const names = sorts.map( ( { path } ) => JSON.stringify( path ) );
		return sorts.filter( ( _ , index ) => names.indexOf( names[ index ] ) === index );
	},

	// readCondition gives a function that takes the data of a doc.
	readCondition( condition , depth , state , fields ) {
		const wrong = ( message ) => Fields.wrong( "where" , message );
		if ( !Fields.isObject( condition ) ) throw wrong( "A condition must be an object." );
		const kinds = [ "and" , "or" , "field" ].filter( ( name ) => Object.hasOwn( condition , name ) );
		if ( kinds.length !== 1 ) throw wrong( "A condition needs one of field, and and or." );
		const [ kind ] = kinds;
		if ( kind === "field" ) {
			if ( ++state.count > this.mostConditions ) throw wrong( `There can be ${this.mostConditions} conditions at most.` );
			const path = this.path( condition , "where" , fields );
			const ifMissing = this.ifMissing( condition );
			const test = this.readTest( condition );
			return ( data ) => {
				const found = Fields.get( data , path ) ?? ifMissing;
				return found ? test.takes( found.value ) : test.missing;
			};
		}
		const list = condition[ kind ];
		if ( !Array.isArray( list ) ) throw wrong( "and and or must be lists." );
		if ( depth === this.deepest ) throw wrong( `Conditions can be nested ${this.deepest} deep at most.` );
		const inside = list.map( ( one ) => this.readCondition( one , depth + 1 , state , fields ) );
		return kind === "and" ? ( data ) => inside.every( ( one ) => one( data ) ) : ( data ) => inside.some( ( one ) => one( data ) );
	},

	// readTest gives takes for a value, and in missing whether a doc without one matches.
	readTest( condition ) {
		const wrong = ( message ) => Fields.wrong( "where" , message );
		const op = this.need( condition , "op" , "where" );
		if ( typeof op !== "string" ) throw wrong( "op must be a text." );
		if ( op === "is_missing" ) {
			// Whoever sends false would get the opposite of what they want.
			if ( Object.hasOwn( condition , "value" ) ) throw wrong( "is_missing takes no value." );
			return { missing: true , takes: () => false };
		}
		const value = this.need( condition , "value" , "where" );
		const isText = typeof value === "string";
		const plain = Fields.plain( value );
		const than = ( fits ) => {
			if ( !isText && !Fields.isNumber( value ) ) throw wrong( "Only a number or a text can be over or under another." );
			const other = this.ranked( value );
			return ( value ) => {
				const one = this.ranked( value );
				return one.rank === other.rank && fits( this.compare( one , other ) );
			};
		};
		const folded = isText && this.fold( value );
		const reads = {
			is: () => ( value ) => Fields.plain( value ) === plain,
			is_not: () => ( value ) => Fields.plain( value ) !== plain,
			over: () => than( ( order ) => order > 0 ),
			under: () => than( ( order ) => order < 0 ),
			at_least: () => than( ( order ) => order >= 0 ),
			at_most: () => than( ( order ) => order <= 0 ),
			contains: () => ( value ) => typeof value === "string"
				? isText && this.fold( value ).includes( folded )
				: Array.isArray( value ) && value.some( ( item ) => Fields.plain( item ) === plain ),
			starts_with: () => {
				if ( !isText ) throw wrong( "starts_with needs a text." );
				return ( value ) => typeof value === "string" && this.fold( value ).startsWith( folded );
			},
			in: () => {
				if ( !Array.isArray( value ) ) throw wrong( "in needs a list." );
				const list = new Set( value.map( ( item ) => Fields.plain( item ) ) );
				return ( value ) => list.has( Fields.plain( value ) );
			},
		};
		if ( !Object.hasOwn( reads , op ) ) throw wrong( "There is no such op." );
		return { missing: false , takes: reads[ op ]() };
	},

	// readSearch gives a function that takes the data of a doc. Every word has to be the
	// start of one in any of the fields.
	readSearch( search , usual , fields ) {
		const wrong = ( message ) => Fields.wrong( "search" , message );
		const text = this.need( search , "text" , "search" );
		if ( typeof text !== "string" ) throw wrong( "text must be a text." );
		const named = search.fields ?? null;
		if ( named !== null && ( !Array.isArray( named ) || named.length > this.mostConditions ) ) throw wrong( `fields must be a list of ${this.mostConditions} at most.` );
		if ( named?.some( ( path ) => typeof path !== "string" ) ) throw wrong( "fields must be a list of texts." );
		const paths = named?.map( ( path ) => Fields.path( path , "search" ) ) ?? usual;
		if ( paths.length === 0 ) throw wrong( "The collection has no indexes.text, so say which fields to search." );
		fields.push( ...paths );
		const words = this.words( text );
		if ( words.length > this.mostConditions ) throw wrong( `A search can have ${this.mostConditions} words at most.` );
		return ( data ) => {
			if ( words.length === 0 ) return true;
			const there = paths.map( ( path ) => this.wordsAt( data , path ) );
			return words.every( ( want ) => there.some( ( words ) => words.some( ( word ) => word.startsWith( want ) ) ) );
		};
	},

	// Text.

	// fold writes a text so that case, accents and other forms of the same letter make no
	// difference.
	fold( text ) {
		if ( /^[\0-\x7f]*$/.test( text ) ) return text.toLowerCase();
		return text.normalize( "NFKD" ).toLowerCase().normalize( "NFKD" ).replace( /\p{M}+/gu , "" );
	},

	// words gives the words of a text, folded, each once.
	words( text ) {
		return [ ...new Set( this.fold( text ).match( this.word ) ) ];
	},

	wordsAt( data , path ) {
		if ( !this.known.has( data ) ) this.known.set( data , new Map() );
		const [ known , place ] = [ this.known.get( data ) , Fields.show( path ) ];
		if ( !known.has( place ) ) {
			const value = Fields.get( data , path )?.value;
			known.set( place , typeof value === "string" ? this.words( value ) : [] );
		}
		return known.get( place );
	},

	// Order: null, false, true, numbers, texts, then lists and objects.

	ranked( value ) {
		if ( value === null ) return { rank: 0 , value };
		if ( typeof value === "boolean" ) return { rank: value ? 2 : 1 , value };
		if ( Fields.isNumber( value ) ) return { rank: 3 , value };
		if ( typeof value === "string" ) return { rank: 4 , value , folded: this.fold( value ) };
		return { rank: 5 , value };
	},

	// compare takes texts by their folded form and then as they are.
	compare( one , other ) {
		if ( one.rank !== other.rank ) return one.rank - other.rank;
		if ( one.rank === 3 ) return this.compareNumbers( one.value , other.value );
		if ( one.rank === 4 ) return this.compareTexts( one.folded , other.folded ) || this.compareTexts( one.value , other.value );
		return 0;
	},

	compareTexts( one , other ) {
		return Fields.compareTexts( one , other );
	},

	// compareNumbers goes by the exact value, however long they are.
	compareNumbers( one , other ) {
		if ( typeof one === "number" && typeof other === "number" ) return one - other || 0;
		const [ measured , otherMeasured ] = [ this.measure( one ) , this.measure( other ) ];
		if ( measured.sign !== otherMeasured.sign ) return measured.sign - otherMeasured.sign;
		const order = measured.size - otherMeasured.size || this.compareTexts( measured.digits , otherMeasured.digits );
		return order * measured.sign || this.compareTexts( Fields.plain( one ) , Fields.plain( other ) );
	},

	// measure gives the sign of a number, how many digits it has before the point, and its
	// digits without the zeros around them.
	measure( number ) {
		const [ , minus , whole , part = "" , power = "0" ] = /^(-?)(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/.exec( Fields.digits( number ) );
		const digits = ( whole + part ).replace( /^0+/ , "" );
		if ( digits === "" ) return { sign: 0 , size: 0 , digits };
		const clamped = Math.max( -Fields.mostPower , Math.min( Fields.mostPower , Number( power ) ) );
		return { sign: minus ? -1 : 1 , size: clamped + digits.length - part.length , digits: Fields.withoutZeros( digits ) };
	},

	// Totals.

	readTotals( totals , fields ) {
		const wrong = ( message ) => Fields.wrong( "totals" , message );
		const groupBy = this.entries( totals , "group_by" , "totals" , this.mostGroupFields );
		const values = this.entries( totals , "values" , "totals" , this.mostValues );
		return {
			groupBy: groupBy.map( ( one ) => {
				const by = one.by ?? null;
				if ( by !== null && ![ "day" , "week" , "month" , "year" ].includes( by ) ) throw wrong( "by must be day, week, month or year." );
				const zone = by && this.readZone( one );
				return { path: this.path( one , "totals" , fields ) , by , zone };
			} ),
			values: values.map( ( one ) => {
				const path = this.path( one , "totals" , fields );
				const give = this.need( one , "give" , "totals" );
				const all = [ "sum" , "average" , "smallest" , "largest" ];
				if ( !Array.isArray( give ) || !give.every( ( name ) => all.includes( name ) ) ) throw wrong( "give can have sum, average, smallest and largest." );
				return { path , name: one.field , give };
			} ),
		};
	},

	// readZone gives what writes a moment as a day there.
	readZone( one ) {
		const wrong = () => Fields.wrong( "totals" , "time_zone must be a name such as Europe/Berlin." );
		const name = one.time_zone ?? "UTC";
		if ( typeof name !== "string" || !/^[a-z]/i.test( name ) ) throw wrong();
		try {
			return new Intl.DateTimeFormat( "en-US" , { timeZone: name , calendar: "gregory" , numberingSystem: "latn" , era: "short" , year: "numeric" , month: "2-digit" , day: "2-digit" } );
		} catch {
			throw wrong();
		}
	},

	// total takes the docs in the order of their UUIDs.
	total( totals , docs ) {
		const groups = new Map();
		const group = ( key ) => ( { key , count: 0 , numbers: totals.values.map( () => ( { count: 0 , sum: 0 } ) ) } );
		if ( totals.groupBy.length === 0 ) groups.set( "[]" , group( [] ) );
		for ( const { data } of docs ) {
			const key = totals.groupBy.map( ( by ) => this.groupOf( by , data ) );
			const place = Fields.plain( key );
			if ( !groups.has( place ) ) {
				if ( groups.size === this.mostGroups ) throw this.tooMany();
				groups.set( place , group( key ) );
			}
			const { numbers } = groups.get( place );
			groups.get( place ).count++;
			for ( const [ at , { path } ] of totals.values.entries() ) this.addTo( numbers[ at ] , Fields.get( data , path )?.value ?? null );
		}
		return this.sortGroups( [ ...groups.values() ] ).map( ( { key , count , numbers } ) => ( {
			group: key,
			count,
			values: totals.values.map( ( { name , give } , at ) => this.showNumbers( name , give , numbers[ at ] , count ) ),
		} ) );
	},

	tooMany() {
		const details = { limit: this.mostGroups , size: this.mostGroups + 1 };
		return new HostError( 413 , { code: "too_big" , message: "There are too many groups." , source: "host" , details } );
	},

	sortGroups( groups ) {
		const withOrder = groups.map( ( group ) => ( { group , ranked: group.key.map( ( value ) => this.ranked( value ) ) , plain: group.key.map( ( value ) => Fields.plain( value ) ) } ) );
		const first = ( orders ) => orders.find( ( order ) => order !== 0 ) ?? 0;
		withOrder.sort( ( one , other ) =>
			first( one.ranked.map( ( value , at ) => this.compare( value , other.ranked[ at ] ) ) )
			|| first( one.plain.map( ( value , at ) => this.compareTexts( value , other.plain[ at ] ) ) ) );
		return withOrder.map( ( { group } ) => group );
	},

	groupOf( { path , by , zone } , data ) {
		const value = Fields.get( data , path )?.value ?? null;
		if ( !by ) return value;
		return typeof value === "string" ? this.span( value , by , zone ) : null;
	},

	// span names the day, week, month or year that a date is in. It is null if the text is
	// not a date in the years 1 to 9998, which leaves room for every time zone.
	span( text , by , zone ) {
		const [ , day , hour , minute , second = "0" , sign , offsetHour = "0" , offsetMinute = "0" ] = this.date.exec( text ) ?? [];
		const isNear = ( year ) => year >= 1 && year <= 9998;
		if ( !day || !isNear( Number( day.slice( 0 , 4 ) ) ) ) return null;
		let start = Date.parse( `${day}T00:00:00Z` );
		// Some browsers take February 30 as a day in March.
		if ( Number.isNaN( start ) || new Date( start ).toISOString().slice( 0 , 10 ) !== day ) return null;
		if ( hour ) {
			const offset = ( Number( offsetHour ) * 60 + Number( offsetMinute ) ) * ( sign === "-" ? -1 : 1 );
			const moment = start + ( ( Number( hour ) * 60 + Number( minute ) - offset ) * 60 + Number( second ) ) * 1000;
			const parts = Object.fromEntries( zone.formatToParts( moment ).map( ( { type , value } ) => [ type , value ] ) );
			if ( !parts.era.startsWith( "A" ) || !isNear( Number( parts.year ) ) ) return null;
			start = Date.parse( `${parts.year.padStart( 4 , "0" )}-${parts.month}-${parts.day}T00:00:00Z` );
		}
		const date = new Date( start );
		// A week is named by its Monday.
		if ( by === "week" ) date.setUTCDate( date.getUTCDate() - ( date.getUTCDay() + 6 ) % 7 );
		return date.toISOString().slice( 0 , { day: 10 , week: 10 , month: 7 , year: 4 }[ by ] );
	},

	addTo( numbers , value ) {
		if ( !Fields.isNumber( value ) ) return;
		const number = Number( Fields.digits( value ) );
		if ( !Number.isFinite( number ) ) return;
		numbers.count++;
		numbers.sum += number;
		if ( numbers.count === 1 || this.compareNumbers( value , numbers.smallest ) < 0 ) numbers.smallest = value;
		if ( numbers.count === 1 || this.compareNumbers( value , numbers.largest ) > 0 ) numbers.largest = value;
	},

	showNumbers( field , give , { count , sum , smallest = null , largest = null } , all ) {
		// JSON has only one zero.
		const finite = ( number ) => Number.isFinite( number ) ? number || 0 : null;
		// Without a number the average is 0 / 0.
		const given = { sum: finite( sum ) , average: finite( sum / count ) , smallest , largest };
		return { field , count , left_out: all - count , ...Object.fromEntries( give.map( ( name ) => [ name , given[ name ] ] ) ) };
	},
};
