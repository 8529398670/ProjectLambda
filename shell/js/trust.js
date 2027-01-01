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
	// For how long an account is not looked up again that did what it may not, in milliseconds.
	AGAIN: 5000,
	lookedAgain: new Map(),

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

	// anew looks accounts up again. What is known of them counts until that is there, because docs are
	// checked by it all the time.
	anew( me , ask , ids ) {
		const work = async () => {
			await this.look( me , ask , ids );
			return new Map( ids.map( ( id ) => [ id , this.accounts.get( `${me} ${id}` ) ?? this.nobody() ] ) );
		};
		const done = this.asking.then( work );
		this.asking = done.catch( () => {} );
		return done;
	},

	// again looks an account up that is known already, because it did something that it could not do. It
	// can stand for another one since a merge.
	again( me , ask , account ) {
		const place = `${me} ${account}`;
		const work = async () => {
			if ( account === me || performance.now() - ( this.lookedAgain.get( place ) ?? -Infinity ) < this.AGAIN ) return;
			this.lookedAgain.set( place , performance.now() );
			await this.look( me , ask , [ account ] );
		};
		const done = this.asking.then( work );
		this.asking = done.catch( () => {} );
		return done;
	},

	// unfollowed is for an account of which the host does not show rightly where it went. Then nothing
	// that was signed there counts here.
	unfollowed( error ) {
		if ( error instanceof HostError ) throw error;
		console.error( error );
		return new Set();
	},

	nobody() {
		return { person: null , keys: new Map() , newest: 0 , state: "none" , first: null };
	},

	// root gives the hash of the owner's text that this person knows, and who they are. The owner
	// finds their own by the key that this browser has.
	async root( me ) {
		return this.rootOf( ( await Keys.version( me ) ).list );
	},

	rootOf( list ) {
		return { person: list.person ?? null , sign: list.sign , hash: list.owner?.hash , isOwn: ( one ) => !list.person && one.number === list.key_number && one.sign === list.sign };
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
			// An account that went somewhere signed that itself.
			for ( const { text } of next.flatMap( ( id ) => said.get( id )?.went?.texts ?? [] ) ) by.push( JSON.parse( text ).from );
			next = [ ...new Set( by ) ].filter( ( id ) => !said.has( id ) );
		}
		// All that hangs together first, and then who of them is trusted.
		const root = await this.root( me );
		const found = new Map( await Promise.all( [ ...said ].map( async ( [ id , item ] ) => [ id , await this.check( id , item , root ) ] ) ) );
		found.set( me , await this.own( me , root ) );
		const others = await this.others( me , found );
		for ( const [ one , before ] of others ) if ( before.isSure ) one.state = "changed";
		// Whoever is shown as they were before vouches for nobody: a device that was removed has that key.
		for ( const one of found.values() ) if ( one.first && !one.isOwner && one.state !== "own" && this.isOlder( one , await this.before( one ) ) ) one.state = "changed";
		for ( const id of await Firsts.removed( [ ...found.keys() ] ) ) found.get( id ).isRemoved = true;
		await this.vouch( found , said );
		await this.followed( found , root );
		for ( const [ id , one ] of found ) {
			if ( others.has( one ) && one.state !== "vouched" ) one.state = "changed";
			if ( one.first && !one.isOwner && one.state !== "changed" ) await this.compare( one );
			one.account = id;
			// Also for one that was only looked up on the way, as it is not asked for again. It is there
			// before anything can find the account, or docs of a merged one would be wrong for a moment.
			const { went } = said.get( id ) ?? {};
			if ( went && one.state !== "changed" ) {
				one.same = await Went.same( me , id , went , found ).catch( ( error ) => this.unfollowed( error ) );
				one.stands = Went.standsFor( went , one.same );
			}
			this.accounts.set( `${me} ${id}` , one );
			if ( one.state === "changed" ) continue;
			if ( one.first && id !== me ) await this.keepWhose( one );
			await this.note( id , one.newest );
		}
		for ( const id of ids ) if ( !found.has( id ) ) this.accounts.delete( `${me} ${id}` );
	},

	// Nobody signs whose an account is, so the host could give it to another person, whom somebody vouches
	// for. This browser remembers whose it was. If it knew that person, no other one can have the account.
	// others gives the accounts that another person has now, with what was known.
	async others( me , found ) {
		const all = await Promise.all( [ ...found ].filter( ( [ id , { first } ] ) => first && id !== me ).map( async ( [ id , one ] ) => [ one , await Firsts.of( "persons" , id ) ] ) );
		// Somebody can have given it to the person whom their sign-in was merged with.
		return new Map( all.filter( ( [ one , before ] ) => before && before.person !== this.whose( one ) && !one.givers?.has( before.person ) ) );
	},

	whose( { isOwner , person } ) {
		return isOwner ? "owner" : person;
	},

	async keepWhose( one ) {
		const [ before , isSure ] = [ await Firsts.of( "persons" , one.account ) , one.state !== "new" ];
		if ( !before || isSure && ( !before.isSure || before.person !== this.whose( one ) ) ) await Firsts.keep( "persons" , one.account , { person: this.whose( one ) , isSure } );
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
			const held = item.went ? await Went.heldBy( id , person , item.went , item.keys , root ) : null;
			const keys = await this.keysOf( id , item.keys , held?.texts ?? texts );
			const { number , hash: first } = texts[ 0 ];
			// Every account gets a new key along with each new one of its person, so the host cannot leave out
			// the newest.
			const last = texts.at( -1 ).number;
			// One that came back has the newest key from before until its person makes another one.
			const newest = Math.max( last , held?.last ?? 0 );
			if ( keys.size > 0 && !keys.has( newest ) ) throw new CannotOpen();
			const hashes = new Map( texts.map( ( one ) => [ one.number , one.hash ] ) );
			return { person , isOwner , keys , newest: keys.size > 0 ? newest : 0 , state: isOwner ? "vouched" : "new" , first , number , last , hashes , sign: texts.at( -1 ).sign , ...held && { givers: held.firsts } };
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			return { ...this.nobody() , person , isOwner , state: "changed" };
		}
	},

	// vouch goes from everybody who is trusted to those for whom they vouch, and on from there. Only what
	// their newest key signed counts, because a device that was removed has the older ones. Nor does what somebody signed count who was removed
	// in this browser.
	async vouch( found , said ) {
		for ( let isMore = true; isMore; ) {
			isMore = false;
			for ( const [ id , one ] of found ) {
				if ( one.state !== "new" ) continue;
				for ( const { account , number , hash , signature } of said.get( id ).known ) {
					const by = found.get( account );
					const key = [ "own" , "vouched" ].includes( by?.state ) && !by.isRemoved && number === by.newest && by.keys.get( number );
					if ( !key || hash !== one.first || !await this.isKnown( key , one , signature ) ) continue;
					one.state = "vouched";
					isMore = true;
					break;
				}
			}
		}
	},

	// followed is for whoever was merged with somebody whom this browser knows. The owner signed that they
	// are one, with the first key of both, so nobody is asked about them again. One's own other accounts
	// are known too.
	async followed( found , root ) {
		const known = new Set();
		for ( const one of found.values() ) {
			if ( one.state !== "new" && one.state !== "vouched" ) continue;
			for ( const [ person , first ] of one.givers ?? [] ) {
				if ( person === one.person ) continue;
				const before = await this.before( { person } );
				if ( before?.first === first && !before.isUnchecked ) known.add( `${one.person} ${one.first}` );
			}
		}
		for ( const one of found.values() ) {
			if ( one.state !== "new" ) continue;
			if ( one.person === root.person && one.sign === root.sign ) one.state = "vouched";
			else if ( known.has( `${one.person} ${one.first}` ) ) one.state = "seen";
		}
	},

	async isKnown( { sign } , { person , first } , signature ) {
		try {
			return await Crypt.check( Crypt.fromBase64( sign ) , "person.known" , [ person , Crypt.fromBase64( first ) ] , Crypt.fromBase64( signature ) );
		} catch {
			return false;
		}
	},

	async before( { person } ) {
		return this.seen.get( person ) ?? await Store.kept( "people" , person );
	},

	// isOlder says whether texts of the same person lack one that this browser has seen.
	isOlder( { first , last , hashes } , before ) {
		return before?.first === first && ( before.last > last || Boolean( before.hash ) && hashes.get( before.last ) !== before.hash );
	},

	// compare looks whether this browser knows the person. What it has seen cannot be gone again,
	// and only somebody who is vouched for can have started anew. The key before signs the next one, so
	// whoever has an older one could come with another text after it.
	async compare( one ) {
		const { person , first , last , hashes } = one;
		const before = await this.before( one );
		const isSame = before?.first === first;
		if ( before && ( isSame ? this.isOlder( one , before ) : one.state !== "vouched" ) ) {
			one.state = "changed";
			return;
		}
		// Somebody whom nobody has checked is still that the next time.
		if ( isSame && one.state === "new" && !before.isUnchecked ) one.state = "seen";
		this.remember( person , { first , last , hash: hashes.get( last ) , ...one.state === "new" && { isUnchecked: true } } );
	},

	// note remembers when this browser first heard of the newest key of an account, and heardOf gives that:
	// { number , at }. From then on the host has taken nothing more that an older one signed.
	async note( account , number ) {
		const heard = await this.heardOf( account ) ?? { number: 0 , at: 0 };
		// The clock can have been ahead then.
		if ( number > heard.number || heard.at > Date.now() ) await Firsts.keep( "newest" , account , { number: Math.max( number , heard.number ) , at: Date.now() } );
	},

	heardOf( account ) {
		return Firsts.of( "newest" , account );
	},

	// accept takes somebody for who the host says, because the person said yes to it.
	accept( one ) {
		one.state = "seen";
		this.keepWhose( one ).catch( ( error ) => console.warn( error ) );
		this.remember( one.person , { first: one.first , last: one.last , hash: one.hashes.get( one.last ) } );
	},

	// doubt makes somebody whom this browser knows one whom nobody has checked.
	async doubt( person ) {
		const seen = this.seen.get( person ) ?? await Store.kept( "people" , person );
		if ( seen ) this.remember( person , { ...seen , isUnchecked: true } );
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

	// behind gives the accounts that were merged into one that was looked up. With `isEver` it has those
	// too that were taken apart, because what was signed until then still counts.
	behind( me , account , isEver = false ) {
		const all = this.accounts.get( `${me} ${account}` )?.stands ?? [];
		return isEver ? all : all.filter( ( { is_over } ) => !is_over );
	},

	// isSelf says whether an account is one's own, or was merged into that.
	isSelf( me , account ) {
		return account === me || this.behind( me , me ).some( ( one ) => one.account === account );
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
		}));
		return found;
	},

	// signerOf gives the public key with which an account signed something, or null if this browser
	// does not take it for theirs.
	async signerOf( me , ask , account , number ) {
		const found = ( await this.of( me , ask , [ account ] , new Map( [ [ account , [ number ] ] ] ) ) ).get( account );
		if ( found.state === "changed" ) throw this.changed( me , account );
		const key = found.keys.get( number );
		return key ? Crypt.fromBase64( key.sign ) : null;
	},

	// isOwner says whether an account belongs to the owner of the host. It has been looked up.
	isOwner( me , account ) {
		return this.accounts.get( `${me} ${account}` )?.isOwner === true;
	},

	changed( me , account ) {
		return new HostError( 403 , { code: "key_changed" , message: Text.get( this.isOwner( me , account ) ? "errors.key_changed" : "errors.person_key_changed" ) , source: "browser" , details: { account } } );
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
	async after( { person , key_number , sign } , texts , old , secret , number = key_number + 1 ) {
		const last = texts.at( -1 );
		if ( !last ) return this.make( person , number , secret );
		const known = JSON.parse( last.text );
		if ( known.person !== person || known.number !== key_number || known.sign !== sign ) throw Owner.wrong();
		return this.make( person , number , secret , { hash: Crypt.hashText( last.text ) , secret: old } );
	},

	// keepUp is for somebody who had their key before there were such texts.
	async keepUp( { public_texts } , { person , key_number } , secret ) {
		if ( public_texts && public_texts.length === 0 ) await Transport.send( "person.publish" , await this.make( person , key_number , secret ) );
	},
};
