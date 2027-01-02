// What a doc is after both sides of a mirror changed it. The rules are those of
// src/carry/merging.rs, and tests/alike/merging.json checks both.
//
// Everything here takes values that Fields.read made, and never changes one it was given.
const Merging = {
	// merge puts together what two sides made of the same doc. `base` is the last state that both
	// had. Where only one value can stay, it is that of `one` if `oneWins`. In `clashes` are the
	// fields where that was so.
	merge( base , one , other , oneWins ) {
		const clashes = [];
		const data = this.objects( base , ...oneWins ? [ one , other ] : [ other , one ] , [] , clashes );
		return { data , clashes };
	},

	objects( base , winner , loser , at , clashes ) {
		const names = [ ...new Set( [ base , winner , loser ].flatMap( ( data ) => Object.keys( data ) ) ) ].sort( Fields.compareTexts );
		let merged = {};
		for ( const name of names ) {
			const found = this.values( ...[ base , winner , loser ].map( ( data ) => Fields.get( data , [ name ] ) ) , [ ...at , name ] , clashes );
			if ( found ) merged = Fields.set( merged , [ name ] , found.value , "fields" );
		}
		return merged;
	},

	// values does it for one field. Each side is { value } , or null if it is not there.
	values( base , winner , loser , path , clashes ) {
		if ( Back.isSame( base , loser ) ) return winner;
		if ( Back.isSame( base , winner ) ) return loser;
		const all = [ base , winner , loser ];
		const are = ( is , some ) => some.every( ( one ) => one && is( one.value ) );
		if ( are( ( value ) => Fields.isNumber( value ) && Fields.isHeld( value ) , all ) ) {
			// What each of them added counts.
			const [ was , one , other ] = all.map( ( { value } ) => Number( Fields.digits( value ) ) );
			const sum = one + ( other - was );
			// JSON has only one zero.
			if ( Number.isFinite( sum ) ) return { value: sum || 0 };
		}
		const isSame = Back.isSame( winner , loser );
		if ( are( Array.isArray , [ winner , loser ] ) && ( base ? Array.isArray( base.value ) : !isSame ) ) return { value: this.lists( base?.value ?? [] , winner.value , loser.value ) };
		const isObject = ( value ) => Fields.isObject( value );
		if ( are( isObject , [ winner , loser ] ) && ( !base || isObject( base.value ) ) ) return { value: this.objects( base?.value ?? {} , winner.value , loser.value , path , clashes ) };
		if ( !isSame ) clashes.push( Fields.show( path ) );
		return winner;
	},

	// count says how often each item is there.
	count( items ) {
		const counts = new Map();
		for ( const item of items ) counts.set( item , ( counts.get( item ) ?? 0 ) + 1 );
		return counts;
	},

	// lists gives the list of the winner, without what the other one took out, and with what they put
	// in. That comes after the item that it came after there, or at the end if that one is gone.
	lists( base , winner , loser ) {
		const plain = ( list ) => list.map( ( item ) => Fields.plain( item ) );
		const theirs = plain( loser );
		const [ had , has ] = [ this.count( plain( base ) ) , this.count( theirs ) ];
		const gone = new Map( [ ...had ].map( ( [ item , times ] ) => [ item , Math.max( 0 , times - ( has.get( item ) ?? 0 ) ) ] ) );
		// Of equal items the last ones go, and the last ones are new.
		const merged = [];
		for ( const value of winner.toReversed() ) {
			const item = Fields.plain( value );
			if ( gone.get( item ) > 0 ) gone.set( item , gone.get( item ) - 1 );
			else merged.push( { item , value } );
		}
		merged.reverse();
		const seen = new Map();
		for ( const [ at , item ] of theirs.entries() ) {
			seen.set( item , ( seen.get( item ) ?? 0 ) + 1 );
			if ( seen.get( item ) <= ( had.get( item ) ?? 0 ) ) continue;
			const found = at > 0 ? merged.findLastIndex( ( one ) => one.item === theirs[ at - 1 ] ) : -1;
			merged.splice( at > 0 && found === -1 ? merged.length : found + 1 , 0 , { item , value: loser[ at ] } );
		}
		return merged.map( ( { value } ) => value );
	},
};
