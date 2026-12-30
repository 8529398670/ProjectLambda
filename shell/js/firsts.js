// What nobody signs, and what a dishonest host could say something else about later: the instance of an
// account, the UUID of a collection, which rights were stopped here and who was removed here. This
// browser goes by what it saw first or did itself.
const Firsts = {
	// What this tab knows. On a shared computer nothing else is kept.
	seen: new Map(),

	async of( kind , id ) {
		return await Store.kept( kind , id ) ?? this.seen.get( `${kind} ${id}` ) ?? null;
	},

	async keep( kind , id , value ) {
		this.seen.set( `${kind} ${id}` , value );
		await Store.keep( kind , id , value );
	},

	bad( message ) {
		return new HostError( 500 , { code: "bad_doc" , message , source: "host" } );
	},

	// check is for every page that opens. What an account has is sealed for the host if the owner picked
	// that for its instance, so the host cannot say that it is in another one.
	async check( { me , instance , collections } ) {
		if ( Visits.here ) return;
		const place = await this.of( "places" , me.id );
		if ( place && place !== instance.id ) throw this.bad( "The host says that this account is in another instance than before." );
		if ( !place ) await this.keep( "places" , me.id , instance.id );
		const known = await this.of( "collections" , instance.id ) ?? {};
		const fresh = collections.filter( ( { id , name } ) => id && !Object.hasOwn( known , name ) );
		await this.keepSeenBy( instance.id , collections );
		if ( fresh.length > 0 ) await this.keep( "collections" , instance.id , { ...known , ...Object.fromEntries( fresh.map( ( { id , name } ) => [ name , id ] ) ) } );
	},

	// Who sees the new docs of a collection, as the host says it.
	seenBy( { seen_by , others_can , group } ) {
		return JSON.stringify( [ seen_by ?? "maker" , others_can ?? null , group ?? null ] );
	},

	// keepSeenBy remembers that for collections that this browser sees for the first time, or for all.
	async keepSeenBy( instance , collections , isAll = false ) {
		const known = await this.of( "seen_by" , instance ) ?? {};
		const fresh = collections.filter( ( { id } ) => id && ( isAll || !Object.hasOwn( known , id ) ) );
		if ( fresh.length > 0 ) await this.keep( "seen_by" , instance , { ...known , ...Object.fromEntries( fresh.map( ( one ) => [ one.id , this.seenBy( one ) ] ) ) } );
	},

	async isSeenBySame( instance , collection ) {
		const before = ( await this.of( "seen_by" , instance ) )?.[ collection.id ];
		return before === undefined || before === this.seenBy( collection );
	},

	// sure looks at the collections that somebody picked by name before anything is signed for their
	// UUIDs. One that was deleted for good and made again has another UUID, so then it asks. So it does for one that
	// this browser knows under another name.
	async sure( instance , ids , names ) {
		const known = { ...await this.of( "collections" , instance ) };
		const picked = names.filter( ( name ) => Object.hasOwn( ids , name ) );
		if ( new Set( picked.map( ( name ) => ids[ name ] ) ).size !== picked.length ) throw this.bad( "The host gave one collection two names." );
		// It can have another name now. If nobody gave it one, the host shows something else under that name.
		const before = ( name ) => Object.keys( known ).filter( ( one ) => one !== name && known[ one ] === ids[ name ] );
		const others = picked.filter( ( name ) => Object.hasOwn( known , name ) && known[ name ] !== ids[ name ] && before( name ).length === 0 );
		if ( others.length > 0 && !await Ask.show( Text.get( "api_keys.other_heading" ) , Text.get( "api_keys.other_collection" , { names: others.join( ", " ) } ) , Text.get( "api_keys.other_yes" ) , Text.get( "ask.no" ) ) ) {
			throw new HostError( 409 , { code: "bad_right" , message: Text.get( "api_keys.other_refused" ) , source: "browser" } );
		}
		for ( const name of picked.filter( ( one ) => before( one ).length > 0 ) ) {
			if ( !await Ask.show( Text.get( "api_keys.renamed_heading" ) , Text.get( "api_keys.renamed" , { name , before: before( name ).join( ", " ) } ) , Text.get( "api_keys.renamed_yes" ) , Text.get( "ask.no" ) ) ) {
				throw new HostError( 409 , { code: "bad_right" , message: Text.get( "api_keys.other_refused" ) , source: "browser" } );
			}
			for ( const one of before( name ) ) delete known[ one ];
		}
		await this.keep( "collections" , instance , { ...known , ...Object.fromEntries( picked.map( ( name ) => [ name , ids[ name ] ] ) ) } );
	},

	// stop remembers that a right of an account ended, and stopped gives those that did.
	stop( account , id ) {
		return navigator.locks.request( "lambda-ended" , async () => this.keep( "ended" , account , [ ...new Set( [ ...await this.stopped( account ) , id ] ) ] ) );
	},

	async stopped( account ) {
		return new Set( [ ...await Store.kept( "ended" , account ) ?? [] , ...this.seen.get( `ended ${account}` ) ?? [] ] );
	},

	// remove remembers accounts that were removed, and removed says of which that is so.
	async remove( accounts ) {
		for ( const account of accounts ) await this.keep( "removed" , account , true );
	},

	async removed( accounts ) {
		const all = await Promise.all( accounts.map( ( account ) => this.of( "removed" , account ) ) );
		return accounts.filter( ( _ , at ) => all[ at ] );
	},

	forget() {
		this.seen.clear();
	},
};
