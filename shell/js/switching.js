// Moves docs to the other mode after a collection was switched. Only the browser of somebody who
// manages a doc can do that. It asks each person once, and goes on the next time a page opens if it
// was stopped midway.
const Switching = {
	// How many docs go at the same time, and how often one is tried that others change.
	AT_ONCE: 4,
	TRIES: 5,

	// run looks at every collection of a page that can hold docs of the other mode.
	async run( page ) {
		for ( const collection of page.collections.filter( ( { access } ) => access === "write" ) ) {
			if ( page !== Page.current || page.past ) return;
			await this.look( page , collection );
		}
	},

	async look( page , collection ) {
		const closes = collection.new_docs !== "host-readable";
		// Without the signature of the person there is nothing that the host can read, or that it
		// could be allowed to.
		if ( !closes && !collection.has_sealed || !await Docs.isAllowed( page , collection ) ) return;
		const docs = await this.left( page , collection , closes );
		const people = closes ? await this.peopleOf( page , docs ) : [];
		if ( docs.length > 0 && !await this.mayRun( page , collection , closes , docs.length , people ) ) return;
		const work = [ ...docs ];
		const failed = [];
		await Promise.all( Array.from( { length: this.AT_ONCE } , async () => {
			for ( let doc; ( doc = work.shift() ) && page === Page.current; ) {
				try { await this.one( page , collection , doc.item.id , closes , people ); } catch ( error ) { failed.push( error ); }
			}
		}));
		for ( const error of failed ) console.error( error );
		if ( closes && page === Page.current && await this.isDone( page , collection ) ) await this.end( page , collection );
	},

	// left gives the docs of the other mode, and with `isMine` only those that this account manages.
	async left( page , collection , closes , isMine = true ) {
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const docs = [ ...copy.docs.values() ].filter( ( doc ) => copy.isThere( doc ) && !copy.isBroken( doc ) && Boolean( doc.item.sealed ) !== closes );
		if ( !isMine || docs.length === 0 ) return docs;
		const context = await Sharing.open( page );
		const lists = [ ...new Set( docs.filter( ( { item } ) => item.list ).map( ( { item } ) => item.list.id ) ) ];
		if ( lists.length > 0 ) await context.lists.load( context.ask , lists.map( ( id ) => ( { id , number: 0 } ) ) );
		return docs.filter( ( { item } ) => !item.list || context.lists.rights( item.list.id ) && Sharing.rightsOf( context , item ).manages );
	},

	// isDone says whether the host can read nothing here any more. What is in the trash can come
	// back only for as long as it may.
	async isDone( page , collection ) {
		if ( ( await this.left( page , collection , true , false ) ).length > 0 ) return false;
		for ( let cursor = ""; ; ) {
			const { items , next } = await Docs.ask( page , "docs.trash" , { collection: collection.name , ...cursor && { cursor } } );
			if ( items.some( ( { sealed } ) => !sealed ) ) return false;
			if ( !next ) return true;
			cursor = next;
		}
	},

	// peopleOf gives everybody besides this account who would have the docs after that. The host
	// could have put anybody there while it could read the docs, so the person sees who it is.
	async peopleOf( page , docs ) {
		const context = await Sharing.open( page );
		const lists = new Map( docs.filter( ( { item } ) => item.list ).map( ( { item } ) => [ item.list.id , item ] ) );
		const found = new Set();
		for ( const item of lists.values() ) for ( const id of ( await this.accountsOf( context , item ) ).accounts ) found.add( id );
		found.delete( context.me );
		return [ ...found ];
	},

	// accountsOf gives the members of the list of a doc, everybody that they lead to, and who made
	// what the doc would be sealed with.
	async accountsOf( context , item ) {
		const { lists } = context;
		const members = await Sharing.membersOf( context , item );
		await Sharing.loadGroups( context , members );
		const makers = members.filter( ( { group } ) => group ).map( ( { group } ) => {
			if ( lists.isHosts( group ) ) throw lists.bad( group );
			return lists.secretBy( group );
		});
		if ( !lists.isHosts( item.list.id ) ) makers.push( lists.secretBy( item.list.id ) );
		return { members , accounts: [ ...Sharing.accountsOf( lists , members ) , ...makers ] };
	},

	// mayRun asks once for each time that the mode was signed, so that signing it again asks again.
	// It also does when somebody would get docs whom the person has not seen in the question.
	async mayRun( page , collection , closes , count , people ) {
		const place = `${collection.id} ${page.me.id} ${closes ? "close" : "open"} ${collection.mode.number}`;
		const kept = await Store.kept( "switched" , place );
		if ( kept !== null && ( !kept.isYes || people.every( ( id ) => kept.people.includes( id ) ) ) ) return kept.isYes;
		const lines = [ Text.get( closes ? "switching.close" : "switching.open" , { count , name: collection.name , app: page.app.name } ) ];
		let unchecked = [];
		if ( people.length > 0 ) {
			const context = await Sharing.open( page );
			const names = await Sharing.names( context , people );
			const said = ( ids ) => Sharing.join( ids.map( ( id ) => Sharing.sayOf( names , id ) ) );
			lines.push( Text.get( "switching.people" , { names: said( people ) } ) );
			// The host says what they are called.
			const known = await Trust.of( context.me , context.ask , people );
			const ids = people.filter( ( id ) => known.get( id ).state === "new" );
			if ( ids.length > 0 ) lines.push( Text.get( "switching.unchecked" , { names: said( ids ) } ) );
			unchecked = ids.map( ( id ) => known.get( id ) );
		}
		const text = lines.join( " " );
		const isYes = await Ask.show( Text.get( "switching.heading" ) , text , Text.get( "switching.yes" ) , Text.get( "ask.not_now" ) , { by: page } );
		// Whoever went to another page has not answered.
		if ( page !== Page.current || isYes === null ) return false;
		if ( isYes ) for ( const one of unchecked ) Trust.accept( one );
		await Store.keep( "switched" , place , { isYes , people } );
		return isYes;
	},

	async one( page , collection , id , closes , people = [] ) {
		for ( let at = 1; ; at++ ) {
			try {
				return await ( closes ? this.close( page , collection , id , people ) : this.open( page , collection , id ) );
			} catch ( error ) {
				if ( error.code === "not_found" ) return null;
				if ( error.code !== "changed" || at === this.TRIES ) throw error;
				if ( error.details?.key_number ) await Docs.copy( page , collection ).open( true );
			}
		}
	},

	// open gives the host the key of a doc, which stays the same one.
	async open( page , collection , id ) {
		const item = await Sharing.itemOf( page , collection , id );
		if ( !item.sealed ) return;
		const key = Docs.copy( page , collection ).keyOf( item );
		const input = { collection: collection.name , id , revision: item.revision , key: Crypt.base64( key ) };
		Crypt.wipe( key );
		await Docs.ask( page , "docs.open_up" , input , { action_id: Transport.newId() } );
	},

	// close seals a doc with a new key. Its files keep theirs, under the new one.
	async close( page , collection , id , people ) {
		const { name } = collection;
		const copy = Docs.copy( page , collection );
		await copy.open();
		const [ item , held ] = await Promise.all( [ Docs.ask( page , "docs.get" , { collection: name , id } ) , Docs.ask( page , "docs.key" , { collection: name , id } ) ] ).catch( ( error ) => {
			if ( error.code === "end_to_end" ) return [ null ];
			throw error;
		});
		if ( !item || item.sealed ) return;
		// What this browser signs has to be the doc that it asked for, and not from before what it knows.
		const known = copy.docs.get( item.uuid )?.item;
		if ( item.id !== id || known && ( known.id !== id || item.revision < known.revision || known.sealed && item.revision === known.revision ) ) throw copy.bad( id );
		if ( item.revision !== held.revision ) throw Docs.failure( 409 , "changed" , "The doc changed meanwhile." );
		const list = item.list && await this.listFor( page , collection , item , people );
		const act = { action_id: Transport.newId() };
		// As text, because numbers can have more digits than a script keeps.
		const data = Fields.read( held.data );
		const { item: next , note } = await copy.seal( item , id , data , false , act , Docs.about( collection , [] , data ) , list , this.filesKeys( item , held ) );
		const sealed = { ...next , ...item.delete_at && { delete_at: item.delete_at } };
		const { results } = await Docs.ask( page , "docs.batch" , { changes: [ Docs.entryOf( collection , sealed , { ...note , closes: true } ) ] } , act );
		copy.hasSealed = true;
		copy.learn( sealed , results[ 0 ] );
	},

	filesKeys( { uuid } , held ) {
		const key = Crypt.fromBase64( held.key );
		const older = held.files_keys ? Crypt.open( key , "doc.files" , [ uuid ] , Crypt.fromBase64( held.files_keys ) ) : new Uint8Array();
		const keys = Array.from( { length: older.length / 32 } , ( _ , at ) => older.slice( at * 32 , at * 32 + 32 ) );
		if ( held.new_files ) keys.push( Crypt.subkey( key , "doc.files-key" ) );
		Crypt.wipe( key , older );
		return keys;
	},

	// listFor gives a signed list for a doc. The host made the one of some that it can read, and
	// nothing that is sealed counts under such a list.
	async listFor( page , collection , item , people ) {
		const context = await Sharing.open( page );
		const { members , accounts } = await this.accountsOf( context , item );
		if ( accounts.some( ( id ) => id !== context.me && !people.includes( id ) ) ) throw this.stranger( item );
		if ( !context.lists.isHosts( item.list.id ) ) return item.list.id;
		const others = members.filter( ( { account } ) => account !== context.me );
		if ( item.owner === context.me && others.length === 1 && others[ 0 ].group && !others[ 0 ].until ) {
			return Sharing.listOf( page , context , collection , others[ 0 ].group , others[ 0 ].can );
		}
		const all = Sharing.apply( members , [ Sharing.manager( context.me ) ] );
		return Sharing.saveOwn( page , context , collection , item , () => all , all , { isOpen: false } );
	},

	// stranger is for a doc that somebody got after the person was asked. The next time it asks again.
	stranger( { id } ) {
		return new HostError( 409 , { code: "bad_list" , message: `Somebody else has the doc ${id} by now.` , source: "browser" } );
	},

	// end takes back that the host can read the collection.
	async end( page , collection ) {
		await Docs.signMode( page , collection , false , ( mode ) => Docs.ask( page , "collections.sign_mode" , { collection: collection.name , ...mode } ) , async () => {
			await Docs.lookAgain( page );
			return page.collections.find( ( { id } ) => id === collection.id );
		});
	},
};
