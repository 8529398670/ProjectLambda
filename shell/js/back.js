// Says how a change of a doc is taken back, and takes it back. The rules are those of
// src/actions/note.rs and src/actions/back.rs, and tests/alike/undo.json checks both.
//
// Everything here takes values that Fields.read made, and never changes one it was given.
const Back = {
	// Notes.

	// changesOf says what a verb made different in a doc.
	changesOf( verb , input , before , after ) {
		const path = () => Fields.path( input.field , "field" );
		switch ( verb ) {
			case "docs.create": return [ { kind: "made" } ];
			case "docs.delete": return [ { kind: "deleted" } ];
			case "docs.restore": return [ { kind: "restored" } ];
			case "docs.replace": return this.fields( [ ...new Set( [ ...Object.keys( before ) , ...Object.keys( after ) ] ) ].map( ( name ) => [ name ] ) , before , after );
			case "docs.set": return this.fields( Object.keys( input.fields ).map( ( text ) => Fields.path( text , "fields" ) ) , before , after );
			case "docs.remove": return this.fields( input.fields.map( ( text ) => Fields.path( text , "fields" ) ) , before , after );
			case "docs.add_to_number": return this.number( path() , input.by , before , after );
			case "docs.add_to_list": return this.added( path() , before , after );
			case "docs.remove_from_list": return this.removed( path() , before , after );
			default: throw new TypeError( `${verb} does not change one doc.` );
		}
	},

	// has gives an object with a value only if there is one.
	has( name , found ) {
		return found ? { [ name ]: found.value } : {};
	},

	isSame( one , other ) {
		return Boolean( one ) === Boolean( other ) && ( !one || Fields.plain( one.value ) === Fields.plain( other.value ) );
	},

	// comparePaths has the order in which the host goes through them.
	comparePaths( one , other ) {
		for ( let at = 0; at < Math.min( one.length , other.length ); at++ ) {
			const order = Fields.compareTexts( one[ at ] , other[ at ] );
			if ( order !== 0 ) return order;
		}
		return one.length - other.length;
	},

	fields( paths , before , after ) {
		// Which objects on the way were there when each field was written.
		let there = before;
		const fields = [];
		for ( const path of paths.sort( ( one , other ) => this.comparePaths( one , other ) ) ) {
			const [ old , now ] = [ Fields.get( before , path ) , Fields.get( after , path ) ];
			const made = now ? this.missing( there , path ) : 0;
			if ( now ) there = Fields.set( there , path , null , "fields" );
			if ( !this.isSame( old , now ) ) fields.push( { path: Fields.show( path ) , made , ...this.has( "before" , old ) , ...this.has( "after" , now ) } );
		}
		return fields.length > 0 ? [ { kind: "fields" , fields } ] : [];
	},

	number( path , by , before , after ) {
		const [ old , now ] = [ Fields.get( before , path ) , Fields.get( after , path ) ];
		if ( this.isSame( old , now ) ) return [];
		return [ { kind: "number" , path: Fields.show( path ) , by , made: this.missing( before , path ) , ...this.has( "before" , old ) , ...this.has( "after" , now ) } ];
	},

	added( path , before , after ) {
		const [ old , now ] = [ before , after ].map( ( data ) => Fields.get( data , path )?.value );
		const items = now.map( ( value , at ) => ( { at , value } ) ).slice( old?.length ?? 0 );
		if ( items.length === 0 && old ) return [];
		return [ { kind: "added" , path: Fields.show( path ) , items , length: now.length , made: this.missing( before , path ) , is_new: !old } ];
	},

	removed( path , before , after ) {
		const [ old , now ] = [ before , after ].map( ( data ) => Fields.get( data , path )?.value ?? [] );
		// What stayed has its order, and nothing that went is equal to it.
		let next = 0;
		const items = old.map( ( value , at ) => ( { at , value } ) ).filter( ( { value } ) => {
			const stays = next < now.length && Fields.plain( now[ next ] ) === Fields.plain( value );
			if ( stays ) next++;
			return !stays;
		});
		return items.length > 0 ? [ { kind: "removed" , path: Fields.show( path ) , items , length: now.length , made: 0 , is_new: false } ] : [];
	},

	// Taking back.

	// take takes back all changes of one doc, of which the first is the last one that was made.
	// If the doc is deleted, `data` is what would come back. It gives the doc after that, the
	// changes for the note of it, and in clashes what it left because someone changed it since.
	take( changes , wasThere , data ) {
		const back = { data , done: [] , clashes: [] , clashed: new Set() };
		let isThere = wasThere;
		for ( const change of changes ) {
			if ( change.kind === "made" || change.kind === "restored" ) isThere = false;
			else if ( change.kind === "deleted" ) isThere = true;
			else if ( !isThere ) back.clashes.push( {} );
			else this.KINDS[ change.kind ].call( this , back , change , change.path === undefined ? null : Fields.path( change.path , "field" ) );
		}
		// It can come back as it was.
		if ( wasThere && !isThere ) return { isThere , data: {} , changes: [ { kind: "deleted" } ] , clashes: [] };
		// In a doc that is there each clash is about a field, and otherwise about all of it.
		const clashes = back.clashes.filter( ( { path } ) => ( path !== undefined ) === isThere );
		if ( !isThere ) return { isThere , data: back.data , changes: [] , clashes: clashes.slice( 0 , 1 ) };
		return { isThere , data: back.data , changes: [ ...wasThere ? [] : [ { kind: "restored" } ] , ...back.done ] , clashes };
	},

	KINDS: {
		fields( back , { fields } ) {
			const done = [];
			for ( const { path: text , made , ...field } of [ ...fields ].reverse() ) {
				const path = Fields.path( text , "fields" );
				const [ before , after ] = [ "before" , "after" ].map( ( side ) => Object.hasOwn( field , side ) ? { value: field[ side ] } : null );
				const now = Fields.get( back.data , path );
				const isOpen = !this.isBlocked( back.data , path );
				// Someone may have done it already.
				if ( isOpen && this.isSame( now , before ) ) continue;
				if ( !isOpen || !this.isSame( now , after ) ) {
					this.clash( back , path );
					continue;
				}
				done.push( { path: text , made: this.write( back , path , before , made ) , ...this.has( "before" , now ) , ...this.has( "after" , before ) } );
			}
			if ( done.length > 0 ) back.done.push( { kind: "fields" , fields: done } );
		},

		number( back , change , path ) {
			if ( this.isBlocked( back.data , path ) ) return this.clash( back , path );
			const now = Fields.get( back.data , path );
			// JSON has only one zero.
			const by = -Number( Fields.digits( change.by ) ) || 0;
			const [ before , after ] = [ "before" , "after" ].map( ( side ) => Object.hasOwn( change , side ) ? { value: change[ side ] } : null );
			let next;
			if ( this.isSame( now , after ) ) {
				// Exactly, as adding rounds.
				next = before;
			} else {
				// Whoever took the field out took the number along.
				if ( !now ) return;
				if ( !Fields.isNumber( now.value ) || !Fields.isHeld( now.value ) ) return this.clash( back , path );
				const sum = Number( Fields.digits( now.value ) ) + by;
				if ( !Number.isFinite( sum ) ) return this.clash( back , path );
				next = { value: sum || 0 };
			}
			const made = this.write( back , path , next , change.made );
			back.done.push( { kind: "number" , path: change.path , by , made , ...this.has( "before" , now ) , ...this.has( "after" , next ) } );
		},

		// It takes out the items that were added, and no others equal to them.
		added( back , { items , length , made , is_new } , path ) {
			const now = Fields.get( back.data , path );
			if ( this.isBlocked( back.data , path ) || now && !Array.isArray( now.value ) ) return this.clash( back , path );
			if ( !now ) return;
			const list = now.value;
			const plain = list.map( ( item ) => Fields.plain( item ) );
			const taken = new Set();
			if ( list.length === length && items.every( ( { at , value } ) => plain[ at ] === Fields.plain( value ) ) ) {
				for ( const { at } of items ) taken.add( at );
			} else {
				// Where each is, the last one at the end.
				const places = Map.groupBy( plain.keys() , ( at ) => plain[ at ] );
				for ( const { value } of items ) {
					const at = places.get( Fields.plain( value ) )?.pop();
					if ( at !== undefined ) taken.add( at );
				}
			}
			const left = list.filter( ( _ , at ) => !taken.has( at ) );
			const isGone = is_new && left.length === 0;
			if ( !isGone && taken.size === 0 ) return;
			this.write( back , path , isGone ? null : { value: left } , made );
			const gone = list.map( ( value , at ) => ( { at , value } ) ).filter( ( { at } ) => taken.has( at ) );
			back.done.push( { kind: "removed" , path: Fields.show( path ) , items: gone , length: left.length , made: 0 , is_new: false } );
		},

		// It puts the items back where they were, or at the end if the list is another one since.
		removed( back , { items , length } , path ) {
			const now = Fields.get( back.data , path );
			if ( this.isBlocked( back.data , path ) || now && !Array.isArray( now.value ) ) return this.clash( back , path );
			if ( items.length === 0 && now ) return;
			const list = [ ...now?.value ?? [] ];
			const isSame = list.length === length;
			const put = [];
			for ( const { at , value } of items ) {
				const place = isSame ? Math.min( at , list.length ) : list.length;
				list.splice( place , 0 , value );
				put.push( { at: place , value } );
			}
			const made = this.write( back , path , { value: list } );
			back.done.push( { kind: "added" , path: Fields.show( path ) , items: put , length: list.length , made , is_new: !now } );
		},
	},

	// clash says it once for each field.
	clash( back , path ) {
		const shown = Fields.show( path );
		if ( back.clashed.has( shown ) ) return;
		back.clashed.add( shown );
		back.clashes.push( { path: shown , ...this.has( "value" , Fields.get( back.data , path ) ) } );
	},

	// write writes a field, or takes it out with the objects that were made for it. It gives how
	// many it made on the way.
	write( back , path , found , made = 0 ) {
		if ( found ) {
			const missing = this.missing( back.data , path );
			back.data = Fields.set( back.data , path , found.value , "fields" );
			return missing;
		}
		back.data = Fields.remove( back.data , path );
		for ( let left = path.length - 1; left > 0 && left >= path.length - made; left-- ) {
			const object = path.slice( 0 , left );
			if ( Object.keys( Fields.get( back.data , object ).value ).length > 0 ) break;
			back.data = Fields.remove( back.data , object );
		}
		return 0;
	},

	// isBlocked says whether something on the way to a field is not an object.
	isBlocked( data , path ) {
		for ( const [ at ] of path.slice( 0 , -1 ).entries() ) {
			const found = Fields.get( data , path.slice( 0 , at + 1 ) );
			if ( !found ) return false;
			if ( !Fields.isObject( found.value ) ) return true;
		}
		return false;
	},

	// missing says how many objects on the way to a field are not there.
	missing( data , path ) {
		if ( this.isBlocked( data , path ) ) return 0;
		const there = path.slice( 0 , -1 ).findIndex( ( _ , at ) => !Fields.get( data , path.slice( 0 , at + 1 ) ) );
		return there === -1 ? 0 : path.length - 1 - there;
	},
};
