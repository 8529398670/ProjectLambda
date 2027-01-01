// The lists that an account is on, as this tab knows them: every version checked against the one
// before, and the secrets opened. The host keeps them and is not believed about them.
class SharedLists {
	// How many are asked for at once.
	static MOST = 500;
	// How often a change starts over because somebody was faster.
	static TRIES = 10;
	// For how long a list needs no new secret after that was looked at, in milliseconds.
	static FRESH_FOR = 10_000;

	// With `isApart` they come out of a file, and nothing is remembered of them.
	constructor( account , isApart = false ) {
		// `lists` has { versions , secrets , said , sure } by UUID. A version is { list , text , hash , by ,
		// key_number } at the place of its number, `secrets` has those that are open, by number, and
		// `sure` is the number of the last version that is proven.
		// `keysThere` has the keys of one's accounts in the places that lists came along from.
		Object.assign( this , { account , isApart , lists: new Map() , loading: Promise.resolve() , keysThere: new Map() , soughtKeys: new Map() } );
	}

	bad( id ) {
		return new HostError( 500 , { code: "bad_list" , message: "The host gave a list that is not right." , source: "host" , details: { list: id } } );
	}

	newest( id ) {
		return this.lists.get( id )?.versions.at( -1 )?.list ?? null;
	}

	number( id ) {
		return this.newest( id )?.number ?? 0;
	}

	// load gets the lists of `wanted`, which has { id , number }, up to those numbers at least. With
	// `fresh` it asks in any case. One that the host does not give is not there after that.
	load( ask , wanted , fresh = false ) {
		const work = async () => {
			const missing = new Map( wanted.filter( ( { id , number } ) => fresh || this.number( id ) < number || !this.lists.has( id ) ).map( ( one ) => [ one.id , one ] ) );
			if ( missing.size === 0 ) return;
			const groups = await this.read( ask , [ ...missing.keys() ] );
			// Their secrets can be sealed for a group, and it says who is in it. One that came along from
			// another place leads to the one that came after it.
			const known = new Set( missing.keys() );
			for ( let next = groups; next.size > 0; ) {
				const ids = [ ...next ].filter( ( id ) => !known.has( id ) );
				for ( const id of ids ) known.add( id );
				next = await this.read( ask , ids );
			}
			for ( const { id , number } of missing.values() ) if ( this.lists.has( id ) && this.number( id ) < number ) throw this.bad( id );
		};
		const done = this.loading.then( work );
		this.loading = done.catch( () => {} );
		return done;
	}

	// read gives the groups that are on the lists.
	async read( ask , ids ) {
		const groups = new Set();
		for ( let at = 0; at < ids.length; at += SharedLists.MOST ) {
			const some = ids.slice( at , at + SharedLists.MOST );
			const lists = some.map( ( id ) => ( { id , after: this.number( id ) } ) );
			const get = async () => ( await ask( "lists.read" , { lists } ) ).items;
			const items = await ( this.isApart || Visits.here ? get() : Kept.lists( this.account , lists , get ) );
			const given = new Map( items.map( ( item ) => [ item.id , item ] ) );
			await this.know( ask , [ ...given.values() ] );
			for ( const id of some ) {
				if ( !given.has( id ) ) this.lists.delete( id );
				for ( const { group } of this.newest( id )?.members ?? [] ) if ( group ) groups.add( group );
				const heir = this.lists.get( id )?.said.heir;
				if ( heir ) groups.add( heir );
			}
		}
		return groups;
	}

	// know checks what the host gave and adds it to what is known.
	async know( ask , items ) {
		const wants = new Map();
		for ( const { by , key_number } of items.flatMap( ( { versions } ) => versions ) ) wants.set( by , [ ...wants.get( by ) ?? [] , key_number ] );
		// Whether these are proven can be another thing than the last time.
		for ( const { versions , sure = 0 } of items.map( ( { id } ) => this.lists.get( id ) ).filter( Boolean ) ) for ( const { by , isHosts } of versions.slice( sure ) ) if ( !isHosts && !wants.has( by ) ) wants.set( by , [] );
		if ( wants.size > 0 ) await Trust.of( this.account , ask , [ ...wants.keys() ] , wants );
		await Promise.all( items.map( async ( { id , name , due , versions , keys , older , was = null , heir = null , ...more } ) => {
			const known = this.lists.get( id ) ?? { versions: [] , secrets: new Map() };
			const all = [ ...known.versions ];
			for ( const one of versions ) all.push( await this.check( ask , id , one , all.at( -1 ) ) );
			if ( all.length === 0 ) throw this.bad( id );
			const seen = this.isApart || known.versions.length > 0 ? null : await Store.kept( "lists" , id );
			// An older version than this browser has seen, or another one.
			if ( seen && all[ seen.number - 1 ]?.hash !== seen.hash ) throw this.bad( id );
			// Nobody goes back to an older key, except a device that was removed.
			const least = new Map();
			for ( const one of all ) {
				if ( one.key_number < least.get( one.by ) ) throw this.bad( id );
				least.set( one.by , one.key_number );
			}
			if ( was && was !== this.account && !this.keysThere.has( was ) ) this.keysThere.set( was , await Keys.of( was ).catch( () => null ) );
			await this.openMerged( keys );
			const { hash , list: { number } } = all.at( -1 );
			const wasSure = seen ? seen.sure ?? seen.number : known.sure ?? 0;
			const sure = this.isApart ? number : this.sureOf( all , wasSure );
			if ( !this.isApart && ( versions.length > 0 && seen?.number !== number || sure !== wasSure ) ) Store.keep( "lists" , id , { number , hash , sure } );
			const secrets = all.at( -1 ).list.secret.number === known.versions.at( -1 )?.list.secret.number ? known.secrets : new Map();
			this.lists.set( id , { versions: all , secrets , sure , said: { name , due , keys , older , was , heir , no_keys: more.no_keys === true , opened_by_keys: more.opened_by_keys ?? [] } } );
		}));
	}

	// openMerged gets the keys of accounts that were merged into this one, for which the secret of a list can
	// be sealed. The tab can have had the lists before it heard of the merge, so it looks at all of them.
	async openMerged( wanted = [ ...this.lists.values() ].flatMap( ( { said } ) => said.keys ) ) {
		if ( Trust.behind( this.account , this.account ).length === 0 ) return;
		for ( const { member , number } of wanted ) {
			if ( member === this.account || !this.isMine( member ) || this.keysThere.get( member )?.all.has( number ) ) continue;
			// Every answer with docs comes by here, and one that is missing is not asked for each time.
			if ( performance.now() - ( this.soughtKeys.get( member ) ?? -Infinity ) < Trust.AGAIN ) continue;
			this.soughtKeys.set( member , performance.now() );
			this.keysThere.set( member , await Keys.of( member , this.keysThere.has( member ) ).catch( () => null ) );
		}
	}

	// sureOf gives the number of the last version that is proven, from the last one that was so when this
	// browser saw it. One is proven if the newest key of its account signed it, and if it comes right after
	// a proven one or that account can say that all in between is right. A device that was removed can still
	// sign with an older key, and so could let somebody in who signs one more.
	sureOf( versions , least ) {
		let sure = least;
		for ( let at = least + 1; at <= versions.length; at++ ) {
			const { isHosts , by , key_number } = versions[ at - 1 ];
			if ( isHosts || key_number >= this.newestOf( by ) && ( at === sure + 1 || this.mayProve( versions , sure , by ) ) ) sure = at;
		}
		return sure;
	}

	// mayProve says whether an account can do that: whoever managed the last version that is proven, and
	// oneself. Of a list that this browser has never seen, it is whoever made it or is known here.
	mayProve( versions , sure , account ) {
		if ( account === this.account || Trust.isOwner( this.account , account ) ) return true;
		if ( sure > 0 ) return this.isManagedBy( versions[ sure - 1 ].list , account , true );
		return account === versions[ 0 ].by || [ "vouched" , "seen" ].includes( Trust.accounts.get( `${this.account} ${account}` )?.state );
	}

	// newestOf gives the number of the newest key of an account that was looked up. Nothing is proven by any
	// other, nor by one of which the host shows no keys or wrong ones.
	newestOf( account ) {
		if ( account === this.account && this.keys ) return this.keys.newest;
		const { state , newest } = Trust.accounts.get( `${this.account} ${account}` ) ?? {};
		return newest > 0 && state !== "none" && state !== "changed" ? newest : Infinity;
	}

	isProven( id ) {
		const { versions , sure } = this.lists.get( id ) ?? {};
		return Boolean( versions ) && sure >= versions.length;
	}

	// needProven throws for a list under which nothing may be sealed, because whoever signed it last may
	// have removed the device that did.
	needProven( id ) {
		if ( !this.isProven( id ) ) throw new HostError( 403 , { code: "unproven_list" , message: Text.get( "sharing.unproven_first" ) , source: "browser" , details: { list: id } } );
	}

	// accept takes a list because the person said that it is right. `shown` is the hash of the version that
	// they saw, and it is false if there is another one by now.
	async accept( id , shown ) {
		const known = this.lists.get( id );
		const { hash , list: { number } } = known.versions.at( -1 );
		if ( hash !== shown ) return false;
		known.sure = number;
		await Store.keep( "lists" , id , { number , hash , sure: number } );
		return true;
	}

	async check( ask , id , { text , signature , by , key_number } , before ) {
		try {
			const list = ListText.read( text );
			// Nobody signs one that the host makes for docs that it can read. Nothing that is sealed
			// counts under it.
			if ( signature === "" && !before && list.id === id && list.number === 1 ) return { list , text , hash: Crypt.hashText( text ) , by , isHosts: true };
			if ( before?.isHosts ) throw new CannotOpen();
			const signer = await Trust.signerOf( this.account , ask , by , key_number );
			if ( list.id !== id || !signer || !await Crypt.check( signer , "list.text" , [ text ] , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
			if ( before && !this.isManagedBy( before.list , by , true ) ) await Trust.again( this.account , ask , by );
			ListText.follows( list , before , this.actsAs( before?.list , by , true ) , Trust.isOwner( this.account , by ) );
			return { list , text , hash: Crypt.hashText( text ) , by , key_number };
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			throw this.bad( id );
		}
	}

	// save makes the next version of a list, or a new one with that ID. `change` gives the members
	// from those that it has. There is a new secret if somebody is gone, if one is due,
	// or with `isShut`, which is for docs that the host could open until now. `also`
	// are those who are on it and did not get the secret yet. `isOpen` is for docs that the host can
	// read, where nobody has to be checked. `share` says what this gives to somebody, so that it can
	// be taken back, and `act` what it is a part of.
	async save( ask , { id , kind , name } , change , { also = [] , isOpen = false , isShut = false , share , act } = {} ) {
		for ( let left = SharedLists.TRIES; ; left-- ) {
			const before = this.lists.get( id )?.versions.at( -1 );
			const [ at , numbers ] = [ Date.now() , new Map( [ ...this.lists.keys() ].map( ( id ) => [ id , this.number( id ) ] ) ) ];
			const input = await this.write( ask , { id , kind , ...!before && { name } } , before , change( before?.list.members ?? [] ) , also , { isOpen , isShut } );
			try {
				await ask( "lists.save" , { ...input , ...share && { share } } , act );
				await this.load( ask , [ { id } ] , true );
				const list = JSON.parse( input.text );
				this.checkSaved( input.text , list );
				await this.renewed( list , before?.list , at , numbers , input.keys );
				return this.newest( id );
			} catch ( error ) {
				if ( error.code !== "changed" || left === 0 ) throw error;
				// Another device has newer keys, or somebody changed the list first.
				this.keys = await Keys.of( this.account , true );
				if ( error.details.member ) Trust.accounts.delete( `${this.account} ${error.details.member}` );
				// A group that is only now put on the list can have a newer secret too.
				const groups = [ ...this.newest( id )?.members ?? [] , ...change( before?.list.members ?? [] ) ].filter( ( { group } ) => group ).map( ( { group } ) => group );
				await this.load( ask , [ ...new Set( [ id , ...groups ] ) ].map( ( id ) => ( { id } ) ) , true );
				// There is one that this account does not get to.
				if ( !before && !error.details.member && !error.details.key_number && !this.lists.has( id ) ) throw error;
			}
		}
	}

	// move saves the next version of two groups in one step, so that nobody is in both or in neither.
	// `parts` has { id , change , isShut } of the first and of the second one.
	async move( ask , parts ) {
		for ( let left = SharedLists.TRIES; ; left-- ) {
			const [ at , numbers ] = [ Date.now() , new Map( [ ...this.lists.keys() ].map( ( id ) => [ id , this.number( id ) ] ) ) ];
			const made = [];
			for ( const { id , change , isShut } of parts ) {
				const before = this.lists.get( id ).versions.at( -1 );
				made.push( { id , before , input: await this.write( ask , { id } , before , change( before.list.members ) , [] , { isShut } ) } );
			}
			try {
				await ask( "groups.move" , { from: made[ 0 ].input , to: made[ 1 ].input } );
			} catch ( error ) {
				if ( error.code !== "changed" || left === 0 ) throw error;
				this.keys = await Keys.of( this.account , true );
				if ( error.details.member ) Trust.accounts.delete( `${this.account} ${error.details.member}` );
				await this.load( ask , parts.map( ( { id } ) => ( { id } ) ) , true );
				continue;
			}
			await this.load( ask , parts.map( ( { id } ) => ( { id } ) ) , true );
			for ( const { before , input } of made ) {
				const list = JSON.parse( input.text );
				this.checkSaved( input.text , list );
				await this.renewed( list , before.list , at , numbers , input.keys );
			}
			return;
		}
	}

	// checkSaved throws if the host did not keep a list that it took. Whoever is not on it any more does
	// not get to see it.
	checkSaved( text , { id , number , members } ) {
		const saved = this.lists.get( id )?.versions[ number - 1 ];
		const isGone = !this.lists.has( id ) && this.rightsIn( { members } , this.account , Date.now() , ( group ) => this.newest( group ) ) === null;
		if ( !isGone && saved?.hash !== Crypt.hashText( text ) ) throw this.bad( id );
	}

	// What this browser knows of the secret of a list: `at` is when it made one, `groups` has the
	// numbers that the groups on it had then, `keys` which key of each member it was sealed to, and `ends`
	// when links to it end. The host says too when a new secret is due, but it could keep that to itself.
	async madeOf( id ) {
		return { at: 0 , groups: {} , keys: {} , ends: [] , ...await Firsts.of( "renewed" , id ) };
	}

	noteMade( id , change ) {
		return navigator.locks.request( "lambda-renewed" , async () => Firsts.keep( "renewed" , id , change( await this.madeOf( id ) ) ) );
	}

	// isDue says whether somebody had the secret that a list has now, and is not on it any more: they
	// left, their time is over, they are out of a group, or a link ended. Or somebody on it has a newer key,
	// because then a device that they removed had it. Nobody signs when a secret was made. So a browser
	// that did not make one since then makes one more.
	async isDue( id , ask , now = Date.now() ) {
		const { versions } = this.lists.get( id ) ?? {};
		if ( !versions || this.isHosts( id ) ) return false;
		const { list } = versions.at( -1 );
		if ( versions.some( ( one ) => ListText.needsNewSecret( list , one.list ) ) ) return true;
		const maker = versions.find( ( one ) => one.list.secret.number === list.secret.number );
		await Trust.of( this.account , ask , [ maker.by ] );
		if ( maker.key_number < this.newestOf( maker.by ) ) return true;
		const made = await this.madeOf( id );
		if ( made.ends.some( ( end ) => end <= now ) ) return true;
		const isOver = ( { members } ) => members.some( ( member ) => ListText.isOver( member , now ) && Date.parse( member.until ) > made.at );
		if ( isOver( list ) || await this.hasNewKeys( ask , id , list , made ) ) return true;
		return list.members.filter( ( { group } ) => group && this.newest( group ) && !this.isHosts( group ) ).some( ( { group } ) => {
			const newest = this.newest( group );
			const since = this.lists.get( group ).versions.filter( ( one ) => one.list.number >= ( made.groups[ group ] ?? 0 ) );
			return isOver( newest ) || since.some( ( one ) => one.list.members.some( ( member ) => !ListText.member( newest , ListText.whoOf( member ) ) ) );
		});
	}

	// wasFresh says whether the same was asked a moment ago and nothing was due. Every save asks.
	async wasFresh( id , ask ) {
		const [ known , now ] = [ this.lists.get( id ) , Date.now() ];
		if ( known.fresh?.keys === this.keys && now - known.fresh.at < SharedLists.FRESH_FOR ) return true;
		if ( await this.isDue( id , ask , now ) ) return false;
		known.fresh = { keys: this.keys , at: now };
		return true;
	}

	// hasNewKeys says whether a member has a newer key than the secret was sealed to, or a group a newer
	// secret. For those of whom this browser does not know that, it goes by what they have now.
	async hasNewKeys( ask , id , { members } , made ) {
		const known = await Trust.of( this.account , ask , members.map( ( { account } ) => account ).filter( Boolean ) );
		const now = members.map( ( { account , group } ) => [ account ?? group , account ? known.get( account ).newest : this.newest( group )?.secret.number ?? 0 ] ).filter( ( [ , number ] ) => number > 0 );
		if ( now.some( ( [ who , number ] ) => made.keys[ who ] < number ) ) return true;
		const missing = now.filter( ( [ who ] ) => !Object.hasOwn( made.keys , who ) );
		if ( missing.length > 0 ) await this.noteMade( id , ( made ) => ( { ...made , keys: { ...Object.fromEntries( missing ) , ...made.keys } } ) );
		return false;
	}

	// renewed notes that after a list was saved. `numbers` are from before that, and `sealed` is to which
	// keys the secret went.
	async renewed( list , old , at , numbers , sealed ) {
		const isNew = list.secret.number !== old?.secret.number;
		const added = list.members.filter( ( member ) => member.group && ( isNew || !ListText.member( old , ListText.whoOf( member ) ) ) );
		if ( !isNew && added.length === 0 && sealed.length === 0 ) return;
		const groups = Object.fromEntries( added.map( ( { group } ) => [ group , numbers.get( group ) ?? 0 ] ) );
		const keys = Object.fromEntries( sealed.map( ( { member , number } ) => [ member , number ] ) );
		// Whoever was on it before may have had the same secret with an older key.
		const fresh = Object.fromEntries( Object.entries( keys ).filter( ( [ who ] ) => ![ `account ${who}` , `group ${who}` ].some( ( one ) => old && ListText.member( old , one ) ) ) );
		await this.noteMade( list.id , ( made ) => isNew ? { at , groups , keys , ends: made.ends.filter( ( end ) => end > at ) } : { ...made , groups: { ...made.groups , ...groups } , keys: { ...keys , ...made.keys , ...fresh } } );
	}

	// end notes when a link to a list ends, or that it did.
	end( id , at ) {
		return this.noteMade( id , ( made ) => ( { ...made , ends: [ ...made.ends , at ] } ) );
	}

	async write( ask , { id , kind , name } , before , members , also , { isOpen , isShut } ) {
		if ( before ) this.needProven( id );
		const { newest: key_number , all } = this.keys;
		const old = before?.list;
		const list = { id , kind: old?.kind ?? kind , number: ( old?.number ?? 0 ) + 1 , previous: before?.hash ?? null , secret: old?.secret , members };
		const as = this.actsAs( old , this.account );
		const manages = !old || ListText.isManagedBy( old , as );
		const isNew = !old || manages && Boolean( isShut || this.lists.get( id ).said.due || ListText.needsNewSecret( list , old ) || await this.isDue( id , ask ) );
		let secret;
		if ( isNew ) {
			secret = Crypt.random( 32 );
			const { publicKey } = Crypt.boxPair( Crypt.subkey( secret , "list.box" ) );
			list.secret = { number: ( old?.secret.number ?? 0 ) + 1 , check: Crypt.base64( Crypt.subkey( secret , "list.check" ) ) , box: Crypt.base64( publicKey ) };
		} else if ( manages ) secret = this.secret( id , old.secret.number );
		const text = JSON.stringify( list );
		try {
			const { person } = await Trust.root( this.account );
			ListText.follows( ListText.read( text ) , before , as , person === null );
		} catch ( error ) {
			if ( !( error instanceof WrongList ) ) throw error;
			const said = { no_manager: "Somebody has to manage it." , not_allowed: "Only somebody who manages it can change it." }[ error.code ] ?? error.message;
			throw new HostError( error.code === "not_allowed" ? 403 : 400 , { code: error.code === "not_allowed" ? "not_allowed" : "bad_list" , message: said , source: "host" } );
		}
		const now = Date.now();
		// Whoever's time is over gets nothing of what comes after, until they have more time.
		const isIn = ( member ) => {
			const known = ListText.member( old , ListText.whoOf( member ) );
			return Boolean( known ) && !ListText.isOver( known , now );
		};
		const added = members.filter( ( member ) => !ListText.isOver( member , now ) && ( isNew || also.includes( member.account ?? member.group ) || !isIn( member ) ) );
		const input = { text , key_number , keys: await this.sealFor( ask , list , secret , added , isOpen ) , ...name && { name } };
		if ( isNew && old ) input.older = Crypt.base64( Crypt.seal( secret , "list.older" , [ id , old.secret.number ] , this.secret( id , old.secret.number ) ) );
		input.signature = Crypt.base64( await Crypt.sign( all.get( key_number ).signer , "list.text" , [ text ] ) );
		return input;
	}

	// sealFor seals a secret for members. Whoever has no keys yet waits for it. It does not seal for
	// somebody whom nobody has checked, nor for a group with a secret by somebody like that.
	async sealFor( ask , { id , secret: { number: secret } } , value , members , isOpen ) {
		for ( const { group } of members ) {
			if ( group && !this.newest( group ) ) throw this.bad( group );
			if ( group && !this.isHosts( group ) ) this.needProven( group );
		}
		const known = await Trust.of( this.account , ask , members.map( ( { account , group } ) => account ?? this.secretBy( group ) ) );
		const unchecked = [ ...known ].filter( ( [ , { state } ] ) => state === "new" ).map( ( [ id ] ) => id );
		if ( unchecked.length > 0 && !isOpen ) throw new HostError( 403 , { code: "unchecked" , message: "Nobody has checked yet who somebody on the list is." , source: "browser" , details: { accounts: unchecked } } );
		const keys = [];
		for ( const { account , group } of members ) {
			const found = account ? known.get( account ) : this.newest( group );
			if ( found?.state === "changed" ) throw Trust.changed( this.account , account );
			// Nobody signed one that the host made, so its key can be the host's.
			if ( !found || group && this.isHosts( group ) ) throw this.bad( group );
			const { number , box } = account ? { number: found.newest , box: found.keys.get( found.newest )?.box } : found.secret;
			if ( !box ) continue;
			const member = account ?? group;
			keys.push( { member , number , key: Crypt.base64( Crypt.sealBox( Crypt.fromBase64( box ) , "list.key" , [ id , secret , member ] , value ) ) } );
		}
		return keys;
	}

	// secret gives one that the docs of a list are sealed under. It throws if this account cannot
	// open it.
	secret( id , number ) {
		const { versions , secrets , said } = this.lists.get( id ) ?? {};
		if ( !versions || versions[ 0 ].isHosts ) throw new CannotOpen();
		const newest = versions.at( -1 ).list.secret.number;
		if ( !( number >= 1 && number <= newest ) ) throw new CannotOpen();
		if ( !secrets.has( newest ) ) secrets.set( newest , this.prove( id , newest , this.openNewest( id , said.keys , newest ) ) );
		for ( let at = newest - 1; at >= number; at-- ) {
			if ( secrets.has( at ) ) continue;
			const { key } = said.older.find( ( one ) => one.secret === at ) ?? {};
			if ( !key ) throw new CannotOpen();
			secrets.set( at , this.prove( id , at , Crypt.open( secrets.get( at + 1 ) , "list.older" , [ id , at ] , Crypt.fromBase64( key ) ) ) );
		}
		return secrets.get( number );
	}

	openNewest( id , keys , newest ) {
		const { was } = this.lists.get( id ).said;
		for ( const { member , secret , number , key } of keys ) {
			if ( secret !== newest ) continue;
			try {
				const own = member === this.account ? this.keys : member === was || this.isMine( member ) ? this.keysThere.get( member ) : null;
				const pair = own ? Keys.boxOf( own.all.get( number ) ) : this.boxOf( member , number );
				return Crypt.openBox( pair , "list.key" , [ id , secret , member ] , Crypt.fromBase64( key ) );
			} catch ( error ) {
				// There may be another way in, through a group.
				console.debug( error );
			}
		}
		throw new CannotOpen();
	}

	// boxOf gives the pair of a group, which secrets of other lists are sealed to.
	boxOf( id , number ) {
		return Crypt.boxPair( Crypt.subkey( this.secret( id , number ) , "list.box" ) );
	}

	// prove checks that a secret is the one that the text of the list names. Anybody can seal one
	// to an account.
	prove( id , number , secret ) {
		const { list } = this.lists.get( id ).versions.find( ( one ) => one.list.secret.number === number );
		if ( Crypt.base64( Crypt.subkey( secret , "list.check" ) ) !== list.secret.check ) throw new CannotOpen();
		return secret;
	}

	// forCollection gives what the keys of a collection's docs are sealed with.
	forCollection( id , number , collection ) {
		return Crypt.subkey( this.secret( id , number ) , "list.collection" , collection );
	}

	// Accounts that were merged. Lists go on naming the one that went, and the other one stands for it.

	// isMine says whether an account is this one, or was merged into it.
	isMine( account ) {
		return Trust.isSelf( this.account , account );
	}

	// actsAs gives the account of a list as which another one changes it: the one that manages it, or else
	// one that is on it. What the host has for that is in src/lists/stands.rs.
	actsAs( list , account , isEver = false ) {
		if ( !list || ListText.isManagedBy( list , account ) ) return account;
		const behind = Trust.behind( this.account , account , isEver ).map( ( one ) => one.account );
		const isOn = ( one ) => Boolean( ListText.member( list , `account ${one}` ) );
		return behind.find( ( one ) => ListText.isManagedBy( list , one ) ) ?? ( isOn( account ) ? account : behind.find( isOn ) ) ?? account;
	}

	isManagedBy( list , account , isEver = false ) {
		return ListText.isManagedBy( list , this.actsAs( list , account , isEver ) );
	}

	// rightsIn gives what an account may do by a list, with what those may that were merged into it. With
	// `isEver` it is the most that any of them could. Otherwise it is the less of two rights, unless the
	// more was picked, or nobody else manages the list.
	rightsIn( list , account , now , group , isEver = false ) {
		const order = ( { can } ) => ListText.RIGHTS.indexOf( can );
		const behind = Trust.behind( this.account , account , isEver );
		const own = new Set( [ account , ...behind.map( ( one ) => one.account ) ] );
		const isAlone = list.members.every( ( { account , manages } ) => !manages || own.has( account ) );
		let found = ListText.rights( list , account , now , group );
		for ( const { account: other , takes_more } of behind ) {
			const more = ListText.rights( list , other , now , group );
			if ( !found || !more ) {
				found ??= more;
				continue;
			}
			const takesMost = isEver || takes_more || isAlone && ( found.manages || more.manages );
			const can = ( order( found ) > order( more ) ) === takesMost ? found.can : more.can;
			found = { can , manages: takesMost ? found.manages || more.manages : found.manages && more.manages };
		}
		return found;
	}

	// rights gives what an account may do now, or null.
	rights( id , account = this.account , now = Date.now() ) {
		const list = this.newest( id );
		const own = list && this.rightsIn( list , account , now , ( group ) => this.newest( group ) );
		return own || !list || account !== this.account ? own : this.inherited( id , now );
	}

	// inherited gives what oneself may do with what was under a list in another place: read it, if one
	// could there, or if one is in the group that came after it.
	inherited( id , now ) {
		const { said: { was , heir } } = this.lists.get( id );
		const list = this.newest( id );
		const isOn = was && ListText.rights( list , was , now , ( group ) => this.newest( group ) ) !== null;
		const groups = [ heir , ...list.members.map( ( { group } ) => this.lists.get( group )?.said.heir ) ].filter( Boolean );
		return isOn || groups.some( ( group ) => this.rights( group , this.account , now ) ) ? { can: "read" , manages: false } : null;
	}

	// isHosts says whether the host made a list, for docs that it can read.
	isHosts( id ) {
		return this.lists.get( id )?.versions[ 0 ].isHosts === true;
	}

	// secretBy gives who made the secret that a list has now. They know it for as long as it is the
	// same, also when they are not on the list any more.
	secretBy( id ) {
		const { versions } = this.lists.get( id );
		const { number } = versions.at( -1 ).list.secret;
		return versions.find( ( { list } ) => list.secret.number === number ).by;
	}

	// had gives the most that an account could do in one version of a list. An end date says
	// nothing here, because nobody signs when something was written. Which version a group had then
	// is not signed either, so every one of them counts.
	had( id , number , account ) {
		const { list , isHosts } = this.lists.get( id )?.versions[ number - 1 ] ?? {};
		if ( !list || isHosts ) return null;
		let most = null;
		const groups = list.members.filter( ( { group } ) => group ).map( ( { group } ) => this.lists.get( group )?.versions ?? [] );
		const longest = Math.max( 1 , ...groups.map( ( { length } ) => length ) );
		for ( let at = 0; at < longest; at++ ) {
			const found = this.rightsIn( list , account , -Infinity , ( group ) => this.lists.get( group )?.versions[ at ]?.list , true );
			if ( found && ( !most || ListText.RIGHTS.indexOf( found.can ) > ListText.RIGHTS.indexOf( most.can ) ) ) most = found;
		}
		return most;
	}
}

const Shared = {
	accounts: new Map(),

	// of gives the lists of an account, with the keys that it has now.
	of( account , keys ) {
		if ( !this.accounts.has( account ) ) this.accounts.set( account , new SharedLists( account ) );
		const lists = this.accounts.get( account );
		lists.keys = keys;
		return lists;
	},

	forget() {
		this.accounts.clear();
	},
};
