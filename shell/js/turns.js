// How the two sides of a mirror take turns with one doc. The rules are those of src/carry/turns.rs,
// and tests/alike/turns.json checks both. A browser needs them for docs that the host cannot open.
//
// What a side has is { data , files , delete_at }, with data null in the trash. What it said is that
// with { lost , number , at , is_same }, and what it has now is that with { at , is_gone }.
const Turns = {
	// read takes what write gives.
	read( text ) {
		const all = Fields.read( text );
		const object = ( name ) => Fields.isObject( all[ name ] ) ? all[ name ] : null;
		return { data: object( "data" ) , files: object( "files" ) ?? {} , delete_at: typeof all.delete_at === "string" ? all.delete_at : null , lost: object( "lost" ) };
	},

	write( { data , files , delete_at , lost } ) {
		return JSON.stringify( { data , files , delete_at , lost } );
	},

	content( { data , files , delete_at } ) {
		return { data , files , delete_at };
	},

	isSame( one , other ) {
		const plain = ( value ) => Fields.plain( value );
		// In the trash nothing else counts.
		if ( !one.data || !other.data ) return !one.data && !other.data;
		return plain( one.data ) === plain( other.data ) && one.delete_at === other.delete_at && plain( one.files ) === plain( other.files );
	},

	isLater( one , other ) {
		return Date.parse( one ) > Date.parse( other );
	},

	// combine puts together what two sides made of `base`, and says whether something lost.
	combine( base , one , other , oneWins ) {
		const pick = ( isOne ) => this.content( isOne ? one : other );
		if ( !one.data && !other.data ) return [ pick( true ) , false ];
		if ( !one.data || !other.data ) {
			// One side has it in the trash and the other one does not. What is as it was does not count.
			if ( this.isSame( one , base ) ) return [ pick( false ) , false ];
			if ( this.isSame( other , base ) ) return [ pick( true ) , false ];
			return [ pick( oneWins ) , true ];
		}
		const { data , clashes } = Merging.merge( base.data ?? {} , one.data , other.data , oneWins );
		const files = Merging.merge( base.files , one.files , other.files , oneWins ).data;
		const isOther = one.delete_at === base.delete_at || !oneWins && other.delete_at !== base.delete_at;
		return [ { data , files , delete_at: ( isOther ? other : one ).delete_at } , clashes.length > 0 ];
	},

	// ofOriginal is what the side does next that the doc is from: { word , first , stays }, or null.
	// `first` goes into its history before that, and with `stays` the doc itself stays as it is.
	ofOriginal( now , own , theirs , isOneWay ) {
		const says = ( number , lost = null ) => ( { word: { ...this.content( now ) , lost , number , at: now.at , is_same: false } , first: null , stays: true } );
		// One that was in the trash before anybody saw it goes nowhere.
		if ( !own ) return now.data ? says( 1 ) : null;
		const isChanged = !this.isSame( now , own );
		// Until the other side has followed, it only ever sees this.
		if ( theirs?.number !== own.number ) return isChanged ? says( own.number , own.lost ) : null;
		if ( isOneWay || theirs.is_same ) return isChanged ? says( own.number + 1 ) : null;
		const wins = isChanged && !this.isLater( theirs.at , now.at );
		const [ content , isClash ] = this.combine( own , now , theirs , wins );
		return this.settled( now , theirs , content , isClash , wins , own.number + 1 );
	},

	// ofCopy is what the side does next that has the copy. `now` is null if it has none yet.
	ofCopy( now , own , theirs , isOneWay ) {
		const taken = ( first , stays ) => ( { word: { ...theirs , lost: null , is_same: true } , first , stays } );
		if ( !now ) return own ? null : taken( null , false );
		const isBehind = !own || own.number < theirs.number;
		if ( isOneWay ) {
			// Whoever has the copy can delete it, and then it stays away until they want it back.
			if ( !now.data && !now.is_gone ) return isBehind ? taken( null , true ) : null;
			return isBehind || !this.isSame( now , theirs ) ? taken( null , false ) : null;
		}
		const base = own ?? { data: null , files: {} , delete_at: null };
		const isChanged = !this.isSame( now , base );
		if ( !isBehind ) return isChanged ? { word: { ...this.content( now ) , lost: null , number: theirs.number , at: now.at , is_same: this.isSame( now , theirs ) } , first: null , stays: true } : null;
		if ( !isChanged ) return taken( theirs.lost , false );
		// At the same moment it is the original that counts.
		const wins = this.isLater( now.at , theirs.at );
		const [ content , isClash ] = this.combine( base , now , theirs , wins );
		return this.settled( now , theirs , content , isClash , wins , theirs.number );
	},

	// settled is for when both sides changed something.
	settled( now , theirs , content , isClash , wins , number ) {
		const lost = ( loses , one ) => isClash && loses ? one.data : null;
		// What lost is in the history of its own side anyway.
		const first = lost( wins , theirs ) ?? theirs.lost;
		const tells = lost( !wins , now );
		return {
			stays: this.isSame( content , now ) && !first,
			first,
			word: { ...content , is_same: this.isSame( content , theirs ) && !tells , lost: tells , at: this.isLater( theirs.at , now.at ) ? theirs.at : now.at , number },
		};
	},
};
