// Whose key it is. The host hands out the public keys of accounts, so it could hand out one of its
// own. This browser takes a key of another person because somebody whom it trusts vouches for them,
// or because it has seen them before. For anyone else it says that nobody has checked it.
const Trust = {
	// What is known of each account, by its UUID, and what is being asked.
	accounts: new Map(),
	asking: Promise.resolve(),
	// The first text about each person that this browser has seen, also without room to keep it.
	seen: new Map(),
	// How often the vouchers of vouchers are looked up.
	STEPS: 20,
	MOST: 500,

	// of gives what is known of accounts, by their UUIDs: { person , keys , newest , state , first }.
	// `keys` has { box , sign } by number. The state is "own", "vouched", "seen", "new" for somebody
	// whom nobody has checked, "changed" if they have another key than before, or "none" if they
	// have no key yet. `wants` gives numbers of keys that have to be there, by account.
	async of( me , ask , ids , wants = new Map() ) {
		const isThere = ( id ) => {
			const found = this.accounts.get( `${me} ${id}` );
			return Boolean( found ) && [ ...wants.get( id ) ?? [] ].every( ( number ) => found.keys.has( number ) );
		};
		const work = async () => {
			const missing = [ ...new Set( ids ) ].filter( ( id ) => !isThere( id ) );
			if ( missing.length > 0 ) await this.look( me , ask , missing );
			return new Map( ids.map( ( id ) => [ id , this.accounts.get( `${me} ${id}` ) ?? this.nobody() ] ) );
		};
		// One after the other, so that nothing is asked twice.
		const done = this.asking.then( work );
		this.asking = done.catch( () => {} );
		return done;
	},

	nobody() {
		return { person: null , keys: new Map() , newest: 0 , state: "none" , first: null };
	},

	// root gives the hash of the owner's text that this person knows, and who they are. The owner
	// finds their own by the key that this browser has.
	async root( me ) {
		const { list } = await Keys.version( me );
		return { person: list.person ?? null , hash: list.owner?.hash , isOwn: ( one ) => !list.person && one.number === list.key_number && one.sign === list.sign };
	},

	async look( me , ask , ids ) {
		// What the host says of accounts, also of those who vouch for them.
		const said = new Map();
		let next = ids;
		for ( let left = this.STEPS; next.length > 0 && left > 0; left-- ) {
			for ( let at = 0; at < next.length; at += this.MOST ) {
				const accounts = next.slice( at , at + this.MOST );
				const items = await Kept.people( me , accounts , async () => ( await ask( "people.keys" , { accounts } ) ).items );
				for ( const item of items ) said.set( item.account , item );
			}
			const by = next.flatMap( ( id ) => said.get( id )?.known ?? [] ).map( ( { account } ) => account );
			next = [ ...new Set( by ) ].filter( ( id ) => !said.has( id ) );
		}
		// All that hangs together first, and then who of them is trusted.
		const root = await this.root( me );
		const found = new Map( await Promise.all( [ ...said ].map( async ( [ id , item ] ) => [ id , await this.check( id , item , root ) ] ) ) );
		found.set( me , await this.own( me , root ) );
		await this.vouch( found , said );
		for ( const [ id , one ] of found ) {
			if ( one.first && !one.isOwner ) await this.compare( one );
			this.accounts.set( `${me} ${id}` , one );
		}
		for ( const id of ids ) if ( !found.has( id ) ) this.accounts.delete( `${me} ${id}` );
	},

	// own gives the keys of one's own account. They come out of its own secret, whatever the host
	// says.
	async own( me , { person } ) {
		const { all , newest } = await Keys.of( me );
		const keys = [ ...all ].map( ( [ number , key ] ) => [ number , { box: Crypt.base64( Keys.boxOf( key ).publicKey ) , sign: Crypt.base64( key.sign ) } ] );
		return { ...this.nobody() , person , keys: new Map( keys ) , newest , state: "own" , isOwner: person === null };
	},

	// check finds out whose an account is, and which of its keys that person signed.
	async check( id , item , root ) {
		const { person , is_owner: isOwner } = item;
		try {
			const texts = isOwner ? await this.ownerChain( item.texts , root ) : await this.chain( item.texts , person );
			if ( texts.length === 0 ) return { ...this.nobody() , person };
			const keys = await this.keysOf( id , item.keys , texts );
			const { number , hash: first } = texts[ 0 ];
			return { person , isOwner , keys , newest: Math.max( 0 , ...keys.keys() ) , state: isOwner ? "vouched" : "new" , first , number , last: texts.at( -1 ).number };
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			return { ...this.nobody() , person , state: "changed" };
		}
	},

	// vouch goes from everybody who is trusted to those for whom they vouch, and on from there.
	async vouch( found , said ) {
		for ( let isMore = true; isMore; ) {
			isMore = false;
			for ( const [ id , one ] of found ) {
				if ( one.state !== "new" ) continue;
				for ( const { account , number , hash , signature } of said.get( id ).known ) {
					const by = found.get( account );
					const key = [ "own" , "vouched" ].includes( by?.state ) && by.keys.get( number );
					if ( !key || hash !== one.first || !await this.isKnown( key , one , signature ) ) continue;
					one.state = "vouched";
					isMore = true;
					break;
				}
			}
		}
	},

	async isKnown( { sign } , { person , first } , signature ) {
		try {
			return await Crypt.check( Crypt.fromBase64( sign ) , "person.known" , [ person , Crypt.fromBase64( first ) ] , Crypt.fromBase64( signature ) );
		} catch {
			return false;
		}
	},

	// compare looks whether this browser knows the person. What it has seen cannot be gone again,
	// and only somebody who is vouched for can have started anew.
	async compare( one ) {
		const { person , first , last } = one;
		const before = this.seen.get( person ) ?? await Store.kept( "people" , person );
		const isSame = before?.first === first;
		if ( before && ( isSame ? before.last > last : one.state !== "vouched" ) ) {
			one.state = "changed";
			return;
		}
		// Somebody whom nobody has checked is still that the next time.
		if ( isSame && one.state === "new" && !before.isUnchecked ) one.state = "seen";
		this.remember( person , { first , last , ...one.state === "new" && { isUnchecked: true } } );
	},

	// accept takes somebody for who the host says, because the person said yes to it.
	accept( one ) {
		one.state = "seen";
		this.remember( one.person , { first: one.first , last: one.last } );
	},

	remember( person , seen ) {
		this.seen.set( person , seen );
		Store.keep( "people" , person , seen );
	},

	// chain checks the texts about somebody's key. The first one signs itself, and each key signs
	// the next one.
	async chain( texts , person ) {
		const all = [];
		for ( const { text , signature } of texts ) {
			const { number , previous , sign , ...rest } = JSON.parse( text );
			const before = all.at( -1 );
			const isNext = before ? previous === before.hash && number > before.number : previous === null;
			const signer = Crypt.fromBase64( before?.sign ?? sign );
			if ( rest.person !== person || !isNext || !await Crypt.check( signer , "person.public" , [ text ] , Crypt.fromBase64( signature ) ) ) throw new CannotOpen();
			all.push( { number , sign , hash: Crypt.hashText( text ) } );
		}
		return all;
	},

	// ownerChain does the same for the owner, from the text that this person knows. What came
	// before that one is known by its hash.
	async ownerChain( texts , { hash , isOwn } ) {
		const all = texts.map( ( one ) => OwnerKey.read( one ) );
		const from = all.findLastIndex( ( one ) => hash ? one.hash === hash : isOwn( one ) );
		if ( from === -1 ) throw new CannotOpen();
		await OwnerKey.follow( texts.slice( from ) , all[ from ].hash );
		let first = from;
		while ( first > 0 && all[ first ].previous === all[ first - 1 ].hash ) first--;
		return all.slice( first );
	},

	// keysOf gives the keys of an account that the person signed.
	async keysOf( id , keys , texts ) {
		const signers = new Map( texts.map( ( { number , sign } ) => [ number , sign ] ) );
		const found = new Map();
		await Promise.all( keys.map( async ( { text , signature } ) => {
			const { account , number , box , sign } = JSON.parse( text );
			// It is from before there were such texts, and nothing was shared then.
			if ( !signers.has( number ) ) return;
			const isRight = account === id && await Crypt.check( Crypt.fromBase64( signers.get( number ) ) , "account.public" , [ text ] , Crypt.fromBase64( signature ) );
			if ( isRight ) found.set( number , { box , sign } );
		} ) );
		return found;
	},

	// signerOf gives the public key with which an account signed something, or null if this browser
	// does not take it for theirs.
	async signerOf( me , ask , account , number ) {
		const found = ( await this.of( me , ask , [ account ] , new Map( [ [ account , [ number ] ] ] ) ) ).get( account );
		if ( found.state === "changed" ) throw this.changed( account );
		const key = found.keys.get( number );
		return key ? Crypt.fromBase64( key.sign ) : null;
	},

	// isOwner says whether an account belongs to the owner of the host. It has been looked up.
	isOwner( me , account ) {
		return this.accounts.get( `${me} ${account}` )?.isOwner === true;
	},

	changed( account ) {
		return new HostError( 403 , { code: "key_changed" , message: Text.get( "errors.key_changed" ) , source: "browser" , details: { account } } );
	},

	forget() {
		this.accounts.clear();
		this.seen.clear();
	},
};

// The text about a person's own key, for everybody else to follow. It names none of their devices.
const PersonKey = {
	// make writes the text about a key. The key before it signs it, if others know that one.
	async make( person , number , secret , before = null ) {
		const { publicKey , key } = await Owner.signer( secret );
		const text = JSON.stringify( { person , number , previous: before?.hash ?? null , sign: Crypt.base64( publicKey ) } );
		const signer = before ? ( await Owner.signer( before.secret ) ).key : key;
		return { text , signature: Crypt.base64( await Crypt.sign( signer , "person.public" , [ text ] ) ) };
	},

	// after writes the one about a new key, from the texts that the host has. The last of them has
	// to be about the key that this browser had until now.
	async after( { person , key_number , sign } , texts , old , secret ) {
		const last = texts.at( -1 );
		if ( !last ) return this.make( person , key_number + 1 , secret );
		const known = JSON.parse( last.text );
		if ( known.person !== person || known.number !== key_number || known.sign !== sign ) throw Owner.wrong();
		return this.make( person , key_number + 1 , secret , { hash: Crypt.hashText( last.text ) , secret: old } );
	},

	// keepUp is for somebody who had their key before there were such texts.
	async keepUp( { public_texts } , { person , key_number } , secret ) {
		if ( public_texts && public_texts.length === 0 ) await Transport.send( "person.publish" , await this.make( person , key_number , secret ) );
	},
};
