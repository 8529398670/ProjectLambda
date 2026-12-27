// The last answers of the host about keys, lists, people and apps, for the time without it. They
// are checked in the same way as if the host gave them now, so it is not believed any more than
// that. What is not here says that the host is away, and never that something is gone.
const Kept = {
	// Whether only what is kept counts, because the host does not take this browser any more.
	isClosed: false,

	// ask gives what `work` gets from the host. If the host is away, it gives what was kept, if
	// `fit` can make something of that.
	async ask( name , work , fit = ( kept ) => kept ) {
		if ( Visits.here ) return work();
		return this.orElse( async () => {
			const found = await work();
			Store.keep( "answers" , name , found );
			return found;
		} , async () => {
			const kept = await Store.kept( "answers" , name );
			return kept === null ? null : fit( kept );
		} );
	},

	// orElse does `work` with the host, or else gives what `other` has here.
	async orElse( work , other ) {
		let lost = Away.error();
		if ( !this.isClosed ) {
			try { return await Away.race( work ); } catch ( error ) {
				if ( !( error instanceof HostError ) || !Away.isLost( error ) || !await Away.check() ) throw error;
				lost = error;
			}
		}
		const found = await other();
		if ( found === null ) throw lost;
		return found;
	},

	// people does the same for the public keys of accounts, each by itself.
	async people( me , ids , work ) {
		if ( Visits.here ) return work();
		return this.orElse( async () => {
			const items = await work();
			const given = new Map( items.map( ( item ) => [ item.account , item ] ) );
			// That there is none is an answer too.
			Store.keepAll( "public_keys" , ids.map( ( id ) => [ `${me} ${id}` , { item: given.get( id ) ?? null } ] ) );
			return items;
		} , () => this.each( "public_keys" , me , ids ) );
	},

	// lists does it for the texts of lists. `wanted` has { id , after }, and only what comes after
	// that is given.
	async lists( me , wanted , work ) {
		return this.orElse( async () => {
			const items = await work();
			const given = new Map( items.map( ( item ) => [ item.id , item ] ) );
			const kept = [];
			for ( const { id , after } of wanted ) {
				const item = given.get( id ) ?? null;
				const before = item && after > 0 ? ( await Store.kept( "list_texts" , `${me} ${id}` ) )?.item?.versions ?? [] : [];
				// Without the ones before, it cannot be checked from the start.
				if ( before.length >= after || !item ) kept.push( [ `${me} ${id}` , { item: item && { ...item , versions: [ ...before.slice( 0 , after ) , ...item.versions ] } } ] );
			}
			Store.keepAll( "list_texts" , kept );
			return items;
		} , async () => {
			const found = await this.each( "list_texts" , me , wanted.map( ( { id } ) => id ) );
			const afters = new Map( wanted.map( ( { id , after } ) => [ id , after ] ) );
			if ( found?.some( ( { id , versions } ) => versions.length < afters.get( id ) ) ) return null;
			return found?.map( ( item ) => ( { ...item , versions: item.versions.slice( afters.get( item.id ) ) } ) ) ?? null;
		} );
	},

	async each( kind , me , ids ) {
		const all = await Promise.all( ids.map( ( id ) => Store.kept( kind , `${me} ${id}` ) ) );
		return all.includes( null ) ? null : all.map( ( { item } ) => item ).filter( Boolean );
	},
};
