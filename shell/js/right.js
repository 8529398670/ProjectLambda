// What an account signs for its API keys: one text for each key, with the collections that it can
// open and change, and one with the hashes of all that count now. A lambda that runs with nobody
// there can have one too, which only lets it add docs. src/api_keys/rights.rs has the
// same rules, and tests/alike/rights.json checks both.
const Right = {
	// How many rights an account can have, and how many collections one of them can name.
	MOST: 1000,

	// read gives what the text of one right says, or what is wrong with it as `wrong`.
	read( text ) {
		const isLambda = text.includes( '"kind":"lambda"' );
		const right = this.parse( text , [ "id" , "kind" , "account" , "sign" , isLambda ? "lambda" : "box" , "collections" ] );
		if ( !right ) return { wrong: "text" };
		const { id , kind , account , sign , box , lambda , collections } = right;
		const all = isLambda ? [ "add" ] : [ "read" , "change" ];
		const isNamed = collections === "all" && !isLambda || Fields.isObject( collections ) && Object.entries( collections ).every( ( [ one , can ] ) => ListText.isId( one ) && all.includes( can ) );
		if ( !ListText.isId( id ) || kind !== ( isLambda ? "lambda" : "key" ) || !ListText.isId( account ) || !isNamed ) return { wrong: "text" };
		if ( typeof sign !== "string" || typeof ( isLambda ? lambda : box ) !== "string" ) return { wrong: "text" };
		if ( collections !== "all" && Object.keys( collections ).length > this.MOST ) return { wrong: "too_many" };
		if ( !ListText.isBytes( sign , 32 ) || !isLambda && !ListText.isBytes( box , 1216 ) ) return { wrong: "keys" };
		return { right };
	},

	// readList does the same with the text that says which of them count.
	readList( text ) {
		const list = this.parse( text , [ "account" , "number" , "previous" , "rights" ] );
		if ( !list ) return { wrong: "text" };
		const { account , number , previous , rights } = list;
		const isText = ListText.isId( account ) && Number.isInteger( number ) && number >= 0 && ( previous === null || typeof previous === "string" ) && Fields.isObject( rights ) && Object.entries( rights ).every( ( [ id , hash ] ) => ListText.isId( id ) && typeof hash === "string" );
		if ( !isText ) return { wrong: "text" };
		if ( number < 1 || number > Number.MAX_SAFE_INTEGER ) return { wrong: "number" };
		if ( ( previous !== null ) !== ( number > 1 ) ) return { wrong: "order" };
		if ( Object.keys( rights ).length > this.MOST ) return { wrong: "too_many" };
		return { list };
	},

	// parse reads a text that has exactly these fields and is written in one way only.
	parse( text , fields ) {
		let value;
		try { value = JSON.parse( text ); } catch { return null; }
		const isRight = Fields.isObject( value ) && Object.keys( value ).length === fields.length && fields.every( ( name ) => Object.hasOwn( value , name ) );
		return isRight && JSON.stringify( value ) === text ? value : null;
	},

	// follows says whether a list comes right after the one before, of which it also needs the text.
	follows( list , before , text ) {
		if ( !before ) return list.number === 1;
		return list.account === before.account && list.number === before.number + 1 && list.previous === Crypt.hashText( text );
	},

	// may gives what a right is good for in a collection: "read" or "change" for a key, "add" for a
	// lambda, or null.
	may( { collections } , id ) {
		if ( collections === "all" ) return "change";
		return Object.hasOwn( collections , id ) ? collections[ id ] : null;
	},
};
