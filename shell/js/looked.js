// The docs of one collection that the host can read, as this browser saw them last. They are only
// for the time without the host, which is asked for all of them otherwise.
class Seen {
	// More docs than this are not remembered.
	static MOST = 10_000;

	constructor( place ) {
		// `docs` has { item , isKept } by UUID, as the docs of a Copy.
		Object.assign( this , { place: `${place} seen` , docs: new Map() , ids: new Map() , lists: null , loading: null , saving: Promise.resolve() , isWaiting: false } );
	}

	load() {
		this.loading ??= Store.read( this.place ).then( ( kept ) => {
			for ( const item of kept?.docs ?? [] ) if ( !this.docs.has( item.uuid ) ) this.put( item , true );
		});
		return this.loading;
	}

	put( item , isKept = false ) {
		this.docs.set( item.uuid , { item , isKept } );
		if ( !item.expired || !this.ids.has( item.id ) || this.ids.get( item.id ) === item.uuid ) this.ids.set( item.id , item.uuid );
	}

	isThere( { item } ) {
		return !item.expired && !( item.delete_at && Date.parse( item.delete_at ) <= Date.now() );
	}

	isBroken() {
		return false;
	}

	dataOf( { item } ) {
		return item.data;
	}

	// keep takes whole docs that the host gave. An answer can be older than what is here. What this
	// browser worked out by itself is `learnt`, and the host knows better.
	async keep( items ) {
		await this.load();
		for ( const item of items ) {
			const known = this.docs.get( item.uuid )?.item;
			if ( !Fields.isObject( item.data ) || known && !known.expired && ( known.revision > item.revision || known.revision === item.revision && !known.learnt ) ) continue;
			if ( known || this.docs.size < Seen.MOST ) this.put( item );
		}
		this.save();
	}

	// drop is for a doc that is gone.
	drop( id ) {
		const known = this.docs.get( this.ids.get( id ) )?.item;
		if ( !known || known.expired ) return;
		this.put( { id , uuid: known.uuid , revision: known.revision , expired: true } );
		this.save();
	}

	// lose is for a doc that changed, and nobody here knows how.
	lose( id ) {
		const known = this.docs.get( this.ids.get( id ) )?.item;
		if ( !known || known.expired ) return;
		this.put( { id , uuid: known.uuid , revision: known.revision , expired: true , lost: true } );
		this.save();
	}

	isLost( id ) {
		return this.docs.get( this.ids.get( id ) )?.item.lost === true;
	}

	// learn takes a change that the host has saved.
	async learn( { verb , input , id } , { uuid , revision } , { at , account } ) {
		await this.load();
		const known = this.docs.get( this.ids.get( id ) )?.item;
		if ( known && !known.expired && known.revision >= revision && verb !== "docs.delete" ) return;
		if ( verb === "docs.create" && uuid ) return this.keep( [ { id , uuid , revision , learnt: true , mode: "host-readable" , owner: account , created_at: at , changed_at: at , ...input.delete_at && { delete_at: input.delete_at } , data: Fields.change( verb , input , {} ).data } ] );
		if ( verb === "docs.delete" ) return this.drop( id );
		if ( !known || known.expired || known.revision !== revision - 1 ) return this.lose( id );
		await this.keep( [ { ...known , learnt: true , revision , changed_at: at , ...input.delete_at !== undefined && { delete_at: input.delete_at } , data: Fields.change( verb , input , known.data ).data } ] );
	}

	save() {
		if ( this.isWaiting ) return;
		this.isWaiting = true;
		this.saving = this.saving.then( async () => {
			this.isWaiting = false;
			const docs = [ ...this.docs.values() ];
			if ( docs.every( ( { isKept } ) => isKept ) ) return;
			if ( await Store.write( this.place , { position: "" , mode_number: 0 , mode_sure: 0 } , docs ) ) for ( const doc of docs ) doc.isKept = true;
		});
	}
}

// The docs of a collection as this browser knows them, for Docs.get, list and query. Changes that
// wait are made on it, and never on what the host gave.
class Looked {
	// `from` is a Copy or Seen.
	constructor( from , collection , account ) {
		// `made` has what the changes gave, by ID, and null for a doc that is gone.
		Object.assign( this , { from , collection , account , made: new Map() , lists: from.lists , mirrored: from.mirrored } );
		// Of what the host can read, only docs that somebody looked at are here.
		this.isComplete = from instanceof Copy && from.position !== "";
	}

	known( id ) {
		const doc = this.from.docs.get( this.from.ids.get( id ) );
		return doc && this.from.isThere( doc ) && !this.from.isBroken( doc ) ? doc : null;
	}

	find( id ) {
		return this.made.has( id ) ? this.made.get( id ) : this.known( id );
	}

	// docs gives all of them, by UUID.
	get docs() {
		const all = [ ...this.from.docs.values() ].filter( ( doc ) => !this.made.has( doc.item.id ) && this.known( doc.item.id ) === doc );
		return new Map( [ ...all , ...this.made.values() ].filter( Boolean ).map( ( doc ) => [ doc.item.uuid , doc ] ) );
	}

	// isGone says whether this browser knows that there is no such doc.
	isGone( id ) {
		if ( this.made.has( id ) ) return this.made.get( id ) === null;
		const known = this.from.docs.get( this.from.ids.get( id ) );
		return Boolean( known ) && !known.item.lost && !this.from.isThere( known );
	}

	dataOf( doc ) {
		return doc.made ?? this.from.dataOf( doc );
	}

	// make makes one change, and gives what the verb answers.
	make( { verb , input , id } , at ) {
		const known = this.find( id );
		const isNew = verb === "docs.create";
		if ( isNew && known ) throw Docs.failure( 409 , "id_taken" , "There is already a doc with this ID." );
		if ( !known && !isNew && input.create !== true ) throw this.isComplete || this.isGone( id ) ? Docs.noDoc() : Away.error();
		const base = isNew ? null : input.base_revision ?? null;
		if ( base !== null && base !== ( known?.item.revision ?? null ) ) throw Docs.failure( 412 , "changed" , "The doc changed since it was read." , known ? { revision: known.item.revision } : {} );
		const { data , more } = Fields.change( verb , input , known ? this.dataOf( known ) : {} );
		// It is not known yet which UUID the doc will have.
		const item = known ? { ...known.item } : { id , uuid: id , revision: 0 , mode: this.collection.new_docs , owner: this.account , created_at: at };
		Object.assign( item , { revision: item.revision + 1 , changed_at: at } );
		if ( item.list ) item.by = this.account; else delete item.by;
		if ( input.delete_at !== undefined && [ "docs.create" , "docs.set" ].includes( verb ) ) item.delete_at = input.delete_at;
		this.made.set( id , verb === "docs.delete" ? null : { item , made: data } );
		if ( verb === "docs.set" || verb === "docs.replace" ) more.created = !known;
		return { id , uuid: item.uuid , revision: item.revision , ...more };
	}
}
