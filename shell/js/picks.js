// The owner's pick as this browser believes it. Only a text counts that the owner's newest key
// signed, and none that is older than what this browser has seen. The versions before it say what
// the host could open until then.
const Picks = {
	// The versions that count, the newest last, as { pick , hash }.
	all: [],
	// Whether the host gave none of them the last time, so that nothing more is opened for it.
	isOld: false,
	seen: null,
	// How the pick names this person, by their account.
	names: new Map(),
	// Who gets to a list, as far as it was asked already.
	lets: new Map(),

	// take looks at what the host gave along with a page.
	async take( me , given ) {
		if ( Visits.here ) return;
		this.seen ??= await Store.kept( "pick" , "newest" );
		if ( !given && !this.seen ) return;
		let found = null;
		try {
			const { person } = ( await Keys.version( me ) ).list;
			this.names.set( me , person ?? me );
			if ( given ) found = await this.check( me , given );
		} catch ( error ) {
			// A browser that cannot open docs yet can check nothing either.
			if ( error.code !== "docs_closed" ) console.error( error );
		}
		const isBehind = found && this.seen && this.isBefore( found.at( -1 ) , this.seen );
		if ( isBehind ) console.error( new Error( "The host gave an older pick than before." ) );
		this.isOld = !found || Boolean( isBehind );
		if ( this.isOld ) found = this.seen ? this.unpack( this.seen.texts ) : [];
		else if ( this.seen?.texts.at( -1 ) !== found.at( -1 ).text ) {
			await this.remember( found );
		}
		if ( found.at( -1 )?.hash !== this.all.at( -1 )?.hash ) this.lets.clear();
		this.all = found;
	},

	// remember keeps the versions as the newest that this browser has seen. The next tab has to know
	// them, whatever happens to this one.
	async remember( found ) {
		const { pick: { number , key_number } , hash } = found.at( -1 );
		this.seen = { number , key_number , hash , texts: found.map( ( { text } ) => text ) };
		await Store.keep( "pick" , "newest" , this.seen );
	},

	// A new owner key signs the pick again, so its number comes first.
	isBefore( { pick: { number , key_number } , hash } , seen ) {
		if ( key_number !== seen.key_number ) return key_number < seen.key_number;
		return number < seen.number || number === seen.number && hash !== seen.hash;
	},

	unpack( texts ) {
		return texts.map( ( text ) => ( { text , hash: Crypt.hashText( text ) , pick: Pick.read( text ).pick } ) );
	},

	// check gives every version. The signature of the newest one is enough, because it names the
	// one before by its hash.
	async check( me , { versions , owner_texts } ) {
		const { list } = await Keys.version( me );
		let owner = { number: list.key_number , sign: list.sign };
		if ( list.person ) owner = ( await Trust.ownerChain( owner_texts , await Trust.root( me ) ) ).at( -1 );
		return this.follow( versions , owner );
	},

	async follow( versions , owner ) {
		const all = this.unpack( versions.map( ( { text } ) => text ) );
		const isChain = all.every( ( { pick } , at ) => pick && Pick.follows( pick , all[ at - 1 ]?.pick , all[ at - 1 ]?.hash ) );
		const [ last , signed ] = [ all.at( -1 ) , versions.at( -1 ) ];
		const isRight = isChain && last?.pick.key_number === owner.number && await Crypt.check( Crypt.fromBase64( owner.sign ) , "encryption.pick" , [ last.text ] , Crypt.fromBase64( signed.signature ) );
		if ( !isRight ) throw new CannotOpen();
		return all;
	},

	// newest gives the newest pick by an owner key that is known, or the one that this browser saw
	// if the host gives none, or an older one. Without any, nothing was picked.
	async newest( given , owner ) {
		const seen = this.seen ?? await Store.kept( "pick" , "newest" );
		let last;
		if ( given ) {
			try { last = ( await this.follow( given.versions , owner ) ).at( -1 ); } catch ( error ) { console.error( error ); }
		}
		if ( !last || seen && this.isBefore( last , seen ) ) last = seen && this.unpack( seen.texts ).at( -1 );
		return last?.pick;
	},

	// counts gives what counts for somebody, by how the pick names them.
	counts( instance , name ) {
		const found = Pick.counts( this.all.at( -1 )?.pick , instance , name );
		if ( this.isOld && found.host_access === "all" ) found.host_access = "chosen";
		return found;
	},

	own( { me , instance } ) {
		return this.counts( instance.id , this.names.get( me.id ) );
	},

	// hold gives the collections of a page as the pick has them, whatever the host says.
	hold( page , collections ) {
		if ( Visits.here || this.own( page ).host_access !== "none" ) return collections;
		return collections.map( ( collection ) => ( { ...collection , new_docs: "end-to-end" } ) );
	},

	// namesOf gives how the pick names other accounts. It is null for one whom this browser cannot
	// tell.
	async namesOf( { account , ask } , accounts ) {
		const known = await Trust.of( account , ask , accounts );
		return accounts.map( ( id ) => {
			const { person , isOwner , state } = known.get( id );
			if ( [ "none" , "changed" ].includes( state ) ) return null;
			return isOwner ? id : person;
		});
	},

	// letsHost says whether a lambda could change a doc by itself: whether the host can open the docs
	// of everybody who had it then ("now"), or could until the owner picked something else ("once").
	// Otherwise it gives null.
	async letsHost( copy , { owner , list , sealed } ) {
		const there = sealed?.signed_in;
		// Whoever has only a link knows nobody here, and a file says nothing of a pick.
		if ( Visits.here || copy.lists.isApart ) return "now";
		if ( this.all.length === 0 ) return null;
		const instance = there?.instance ?? copy.instance;
		const place = `${instance} ${list ? `${list.id} ${list.number}` : owner}`;
		if ( !this.lets.has( place ) ) {
			const members = list && copy.lists.lists.get( list.id )?.versions[ list.number - 1 ]?.list.members;
			const accounts = members ? Sharing.accountsOf( copy.lists , members ) : [ owner ];
			this.lets.set( place , await this.letIn( copy , accounts , instance ) );
		}
		return this.lets.get( place );
	},

	async letIn( copy , accounts , instance ) {
		const names = await this.namesOf( { account: copy.account , ask: copy.ask } , accounts );
		if ( names.length === 0 || names.includes( null ) ) return null;
		const isAll = ( { pick } ) => names.every( ( name ) => Pick.counts( pick , instance , name ).host_access === "all" );
		if ( !this.isOld && isAll( this.all.at( -1 ) ) ) return "now";
		return this.all.some( isAll ) ? "once" : null;
	},

	// takes says whether this browser takes what a lambda changed by itself. After the owner picked
	// something else it takes that only of a doc that it does not know yet, because then it cannot
	// tell when the lambda did it.
	async takes( copy , item , isOld ) {
		const lets = await this.letsHost( copy , item );
		return lets === "now" || lets === "once" && ( isOld || !copy.docs.has( item.uuid ) );
	},

	// give seals for the host what opens the docs of this person, and of the lists where the owner
	// picked it for everybody. This browser looks at the signed pick for that, and not at what the
	// host asks for.
	// It says whether the host has everything now.
	async give( page , context ) {
		if ( this.own( page ).host_access !== "all" ) return false;
		const { all } = await Keys.of( page.me.id );
		// At an app's own address there is only what this app needs.
		if ( [ ...all.values() ].some( ( { own } ) => !own ) ) return false;
		const { box , keys } = await context.ask( "escrow.wanted" , {} );
		const given = [];
		for ( const wanted of keys ) {
			try { given.push( await this.sealed( page , context , all , box , wanted ) ); } catch ( error ) { console.error( error ); }
		}
		const right = given.filter( Boolean );
		if ( right.length > 0 ) await context.ask( "escrow.save" , { keys: right } );
		return right.length === keys.length;
	},

	async sealed( page , context , all , box , { account , list , number , collections , docs } ) {
		const own = account && all.get( number );
		if ( account ? account !== page.me.id || !own : !await this.isAllOn( page , context , list ) ) return null;
		const keyOf = ( collection ) => list ? context.lists.forCollection( list , number , collection ) : Keys.forCollection( own , collection );
		const inside = { collections: {} , docs: {} };
		for ( const id of collections ) inside.collections[ id ] = Crypt.base64( keyOf( id ) );
		// The keys of what a lambda made are sealed for the account.
		for ( const { collection , uuid , key } of own ? docs : [] ) {
			inside.docs[ uuid ] = Crypt.base64( Crypt.openBox( Keys.boxOf( own ) , "doc.key.account" , [ collection , uuid , number ] , Crypt.fromBase64( key ) ) );
		}
		const sealed = Crypt.sealBox( Crypt.fromBase64( box ) , "escrow.keys" , [ page.instance.id , list ?? account , number ] , Crypt.utf8( JSON.stringify( inside ) ) );
		return { id: list ?? account , number , sealed: Crypt.base64( sealed ) };
	},

	async isAllOn( page , context , id ) {
		const { lists , ask } = context;
		await lists.load( ask , [ { id } ] , true );
		const members = lists.newest( id )?.members ?? [];
		// Somebody who picked something else could be left out of one that is not proven.
		return await this.isAllFor( page , context , members ) && [ id , ...members.map( ( { group } ) => group ).filter( Boolean ) ].every( ( one ) => lists.isProven( one ) );
	},

	async isAllFor( page , context , members ) {
		const { lists , ask , me } = context;
		await Sharing.loadGroups( context , members , true );
		const names = await this.namesOf( { account: me , ask } , Sharing.accountsOf( lists , members ) );
		return names.length > 0 && names.every( ( name ) => name && this.counts( page.instance.id , name ).host_access === "all" );
	},

	// shuts says whether the host can open the docs of a list until now, and not with these members.
	// Such a list gets a new secret, because the host has the one before.
	async shuts( page , context , id , change ) {
		const members = context.lists.newest( id )?.members;
		if ( !members || context.lists.isHosts( id ) ) return false;
		return this.closes( page , context , members , change( members ) );
	},

	// closes says the same of docs that these members have now, and those after.
	async closes( page , context , members , after ) {
		if ( this.own( page ).host_access !== "all" ) return false;
		return await this.isAllFor( page , context , members ) && !await this.isAllFor( page , context , after );
	},

	// opens says whether a lambda gets to docs by itself. It needs nothing from this browser then,
	// so the call can go on after a restart of the host.
	async opens( page , parts ) {
		if ( page.link || page.past || this.own( page ).host_access !== "all" ) return false;
		if ( !await this.give( page , await Sharing.open( page ) ) ) return false;
		for ( const { collection , ids } of parts ) {
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const docs = ids ? [ ...ids ].map( ( id ) => copy.find( id ) ).filter( Boolean ) : [ ...copy.docs.values() ];
			for ( const doc of docs ) if ( doc.item.sealed && copy.isThere( doc ) && !copy.isBroken( doc ) && await this.letsHost( copy , doc.item ) !== "now" ) return false;
		}
		return true;
	},

	// told gives how to say who can open the docs of this person, or null if the owner picked that
	// nobody is told. It comes from what is so: whether the owner has something that opens them, and
	// what the signed pick lets the host open.
	async told( { person , owner } , { owner_texts , pick , wrap , instances } ) {
		const newest = await this.newest( pick , await OwnerKey.follow( owner_texts , owner.hash ) );
		const counts = instances.map( ( id ) => Pick.counts( newest , id , person ) );
		if ( counts.some( ( { show_recovery: said } ) => said === "hidden" ) ) return null;
		const reaches = counts.map( ( { host_access: access } ) => access );
		const host = [ "all" , "chosen" ].find( ( one ) => reaches.includes( one ) ) ?? "none";
		return `account.opens_${host}${wrap ? "_owner" : ""}`;
	},

	hides( page ) {
		return !Visits.here && !page.link && this.own( page ).show_recovery === "hidden";
	},

	// tidy signs again what a lambda changed by itself, once the host may not open it any more. A
	// browser that comes later could not tell when the lambda did it.
	async tidy( page ) {
		for ( const collection of page.collections.filter( ( { access } ) => access === "write" ) ) {
			if ( this.all.length === 0 || page !== Page.current || page.past ) return;
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			for ( const doc of [ ...copy.docs.values() ] ) {
				if ( page !== Page.current ) return;
				const { item } = doc;
				if ( !item.sealed?.lambda || !copy.isThere( doc ) || copy.isBroken( doc ) || await this.letsHost( copy , item ) !== "once" ) continue;
				if ( item.list && ( copy.lists.rights( item.list.id )?.can ?? "read" ) === "read" ) continue;
				const change = { verb: "docs.set" , input: { fields: {} } , collection , isNew: false , id: item.id , base: null , create: false };
				await Docs.write( page , [ change ] , { action_id: Transport.newId() } ).catch( ( error ) => console.error( error ) );
			}
		}
	},

	textOf( { host , instances , people } , before , key_number ) {
		return JSON.stringify( { number: ( before?.pick.number ?? 0 ) + 1 , previous: before?.hash ?? null , key_number , host , instances , people } );
	},

	// write makes the text of the version after the newest one, and its signature.
	async write( picked , before , key_number , secret ) {
		const text = this.textOf( picked , before , key_number );
		const { key } = await Owner.signer( secret );
		return { text , signature: Crypt.base64( await Crypt.sign( key , "encryption.pick" , [ text ] ) ) };
	},

	// again signs what was picked with a new owner key, if the key until now signed it.
	async again( given , { key_number , sign } , secret ) {
		if ( !given ) return {};
		const last = ( await this.follow( given.versions , { number: key_number , sign } ) ).at( -1 );
		return { pick: await this.write( last.pick , last , key_number + 1 , secret ) };
	},

	forget() {
		Object.assign( this , { all: [] , isOld: false , seen: null } );
		this.names.clear();
		this.lets.clear();
	},
};
