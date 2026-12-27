// What becomes of a change that waited, when it meets a newer state of its doc. The table is in
// PLAN/13-offline.md, and tests/alike/clashes.json has a case for each line of it.
//
// Everything here takes values that Fields.read made, and never changes one it was given.
const Clash = {
	// settle compares a doc as it was when somebody changed it with how it is now. Both are null
	// if there is no such doc. `before` is undefined if this browser did not know the doc. It gives:
	// - `changes`: what to do now, each with a verb and an input. After it, nothing that others
	//   did is lost, apart from what `rule` says of the same field.
	// - `clashes`: the fields in which two values meet, each { path , mine , theirs }. A value is
	//   { value } , or null if there is none. The path is empty if it is about the whole doc.
	// - `isOver`: whether it writes over what somebody else wrote.
	// - `is`: "gone" if somebody deleted the doc, "taken" if its ID belongs to another one.
	settle( { verb , input } , before , now , rule ) {
		const all = { changes: [ { verb , input } ] , clashes: [] };
		if ( verb === "docs.create" ) return now ? { changes: [] , clashes: [] , is: "taken" } : all;
		// Nothing says that it was another one, so the change is made as it would have been online.
		if ( before === undefined && now ) return all;
		if ( before && !now ) return { changes: [] , clashes: [] , ...verb !== "docs.delete" && { is: "gone" } };
		if ( !now ) return all;
		if ( verb === "docs.delete" ) {
			if ( rule === "last" || before && Fields.plain( before ) === Fields.plain( now ) ) return all;
			return { changes: [] , clashes: [ { path: "" , mine: null , theirs: { value: now } } ] };
		}
		const was = before ?? {};
		const mine = Fields.change( verb , input , was ).data;
		if ( this.COUNTS.has( verb ) ) {
			// Both count, unless there is something else now where the number or the list was.
			const path = Fields.path( input.field , "field" );
			const found = Back.isBlocked( now , path ) ? { value: null } : Fields.get( now , path );
			const isSameKind = !found || ( verb === "docs.add_to_number" ? Fields.isNumber( found.value ) : Array.isArray( found.value ) );
			return isSameKind ? all : this.sort( { verb , input } , [ path ] , was , now , mine , rule );
		}
		return this.sort( { verb , input } , this.pathsOf( verb , input , was , mine ) , was , now , mine , rule );
	},

	COUNTS: new Set( [ "docs.add_to_number" , "docs.add_to_list" , "docs.remove_from_list" ] ),

	// pathsOf gives the fields that a change is about. One of a whole doc is about those that it
	// made different.
	pathsOf( verb , input , before , mine ) {
		if ( verb === "docs.set" ) return Object.keys( input.fields ).map( ( text ) => Fields.path( text , "fields" ) );
		if ( verb === "docs.remove" ) return input.fields.map( ( text ) => Fields.path( text , "fields" ) );
		const names = [ ...new Set( [ ...Object.keys( before ) , ...Object.keys( mine ) ] ) ].map( ( name ) => [ name ] );
		return names.filter( ( path ) => !Back.isSame( Fields.get( before , path ) , Fields.get( mine , path ) ) );
	},

	// sort puts each field where it belongs: it is written, or two values meet in it.
	sort( change , paths , before , now , mine , rule ) {
		const [ writes , clashes ] = [ [] , [] ];
		for ( const path of paths ) {
			const own = Fields.get( mine , path );
			if ( Back.isBlocked( now , path ) ) {
				// Something that is no object is on the way there, and only one of the two can stay.
				const above = path.slice( 0 , path.findIndex( ( _ , at ) => at > 0 && !Fields.isObject( Fields.get( now , path.slice( 0 , at ) ).value ) ) );
				clashes.push( { path: Fields.show( above ) , mine: Fields.get( mine , above ) , theirs: Fields.get( now , above ) } );
				continue;
			}
			const found = Fields.get( now , path );
			const isMine = Back.isSame( found , own );
			if ( isMine || Back.isSame( found , Fields.get( before , path ) ) ) writes.push( { path , own } );
			else clashes.push( { path: Fields.show( path ) , mine: own , theirs: found } );
		}
		const isWhole = change.verb === "docs.replace" || this.COUNTS.has( change.verb );
		if ( clashes.length === 0 && !isWhole ) return { changes: [ change ] , clashes };
		const of = ( { path , mine: own } ) => ( { path: Fields.path( path , "fields" ) , own } );
		const wins = rule === "last" ? clashes.map( of ) : [];
		return { changes: this.write( change.input , [ ...writes , ...wins ] ) , clashes: rule === "last" ? [] : clashes , isOver: wins.length > 0 };
	},

	// write gives the changes that give fields these values, or take them out. `about` is the input
	// that they come from, which can say more than the fields.
	write( { fields: _ , data: __ , base_revision: ___ , by: ____ , items: _____ , field: ______ , ...about } , writes ) {
		const [ there , gone ] = [ writes.filter( ( { own } ) => own ) , writes.filter( ( { own } ) => !own ) ];
		const { delete_at , create , ...place } = about;
		const fields = Object.fromEntries( there.map( ( { path , own } ) => [ Fields.show( path ) , own.value ] ) );
		return [
			...( there.length > 0 || delete_at !== undefined ) ? [ { verb: "docs.set" , input: { ...about , fields } } ] : [],
			...gone.length > 0 ? [ { verb: "docs.remove" , input: { ...place , fields: gone.map( ( { path } ) => Fields.show( path ) ) } } ] : [],
		];
	},

	// choose gives the changes after somebody chose one of two values. The other one is written
	// too, first, so that the history has both.
	choose( { path , mine , theirs } , isMine , place ) {
		if ( path === "" ) return isMine ? [ { verb: "docs.delete" , input: place } ] : [];
		const one = ( own ) => this.write( place , [ { path: Fields.path( path , "fields" ) , own } ] );
		return isMine ? one( mine ) : [ ...one( mine ) , ...one( theirs ) ];
	},
};
