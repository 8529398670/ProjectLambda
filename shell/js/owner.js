// The secret of whoever is signed in, which opens their own accounts, and the signed list
// of who holds it. For the owner of the host it is the owner key. Everybody else has the same,
// and their list says whose it is. The host keeps both and is not believed about either. Every list
// has to follow from one that this browser, a link, a passkey or the recovery key knew
// before.
const Owner = {
	// The secret, while the shell is open. It is never saved in the browser.
	secret: null,
	// The newest list: its number, the hash of its text, and what it says.
	version: null,
	// What the host last gave along with that list, such as the sealed account keys. It is
	// null if they may have changed since.
	found: null,
	opening: null,
	// Whether it was opened without the host, so that the rest has to be done when it is back.
	isOld: false,

	// How often a change starts over because another device was faster.
	TRIES: 10,

	get isOpen() {
		return this.secret !== null;
	},

	// open gets the secret at the start, if this browser is on the list.
	open() {
		this.opening ??= this.openHere().catch( ( error ) => {
			this.opening = null;
			throw error;
		});
		return this.opening;
	},

	// again does what waited for the host.
	async again() {
		this.isOld = false;
		this.opening = null;
		await this.open();
	},

	async openHere() {
		const saved = await Device.read();
		// It has never been on a list, so there is nothing to open.
		if ( !saved?.list ) return;
		const found = await this.read( saved.list.number , true );
		await this.believe( async () => {
			const version = await this.follow( found.versions , saved.list );
			await Device.remember( version );
			if ( found.holder?.id !== found.device ) return;
			const pair = await Crypt.deviceBox( saved );
			this.accept( version , await this.unwrap( version , pair , found.holder ) );
			this.found = found;
		});
		if ( Away.isAway || Kept.isClosed ) {
			this.isOld = true;
			return;
		}
		// Someone ended a device or a browser at an app's address, maybe with one that cannot make new keys. If that does
		// not work now, the next start tries again.
		if ( this.isOpen && ( found.is_due || found.holders.some( ( { gone } ) => gone ) ) ) {
			await this.renew().catch( ( error ) => console.error( error ) );
		}
		if ( this.isOpen ) await OwnerKey.keepUp( this.found ?? await this.catchUp() ).catch( ( error ) => console.error( error ) );
		if ( this.isOpen ) await this.giveKeys().catch( ( error ) => console.error( error ) );
	},

	// giveKeys makes the keys of accounts that somebody else made for this person. The host says which
	// they are, so none that this browser knows as somebody else's gets any.
	async giveKeys() {
		const { without_keys: ids = [] } = this.found ?? await this.catchUp();
		if ( ids.length === 0 ) return;
		for ( const id of ids ) {
			const before = await Firsts.of( "persons" , id );
			if ( before && before.person !== ( this.version.list.person ?? "owner" ) ) throw this.wrong();
			for ( let left = this.TRIES; left > 0; left-- ) {
				try {
					await Transport.send( "accounts.save_key" , await this.account( id , this.version.list.key_number , this.secret ) );
					break;
				} catch ( error ) {
					// Another device made a newer key in the meantime.
					if ( error.code !== "changed" || left === 1 ) throw error;
					await this.catchUp();
				}
			}
		}
		await this.catchUp();
	},

	// read asks for the lists from one that is known. With `canBeOld` the last answer is enough if
	// the host is away and that list is in it.
	async read( from , canBeOld = false ) {
		const ask = () => Transport.send( "owner.read" , { from } );
		if ( !from ) return ask();
		if ( canBeOld ) {
			return Kept.ask( "owner" , ask , ( kept ) => {
				const at = kept.versions.findIndex( ( { text } ) => JSON.parse( text ).number === from );
				return at === -1 ? null : { ...kept , versions: kept.versions.slice( at ) };
			});
		}
		const found = await ask();
		Store.keep( "answers" , "owner" , found );
		return found;
	},

	wrong() {
		return new HostError( 0 , { code: "owner_wrong" , message: Text.get( "errors.owner_wrong" ) , source: "browser" } );
	},

	// believe checks what the host said. Whatever cannot be read or opened in it is as
	// wrong as a signature that does not hold.
	async believe( work ) {
		try {
			return await work();
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			throw this.wrong();
		}
	},

	accept( version , secret ) {
		if ( secret !== this.secret ) this.found = null;
		this.version = version;
		this.secret = secret;
	},

	// follow checks each list against the one before, from one that is known by its
	// number and hash, and gives the newest.
	async follow( versions , known ) {
		let before = null;
		for ( const { text , signature } of versions ) {
			const [ list , hash ] = [ JSON.parse( text ) , Crypt.hashText( text ) ];
			if ( !before ) {
				if ( list.number !== known.number || hash !== known.hash ) throw this.wrong();
			} else {
				const follows = list.number === before.number + 1 && list.previous === before.hash && list.person === before.list.person;
				const signer = Crypt.fromBase64( before.list.sign );
				if ( !follows || !await Crypt.check( signer , this.label( list , "list" ) , [ text ] , Crypt.fromBase64( signature ) ) ) throw this.wrong();
			}
			before = { number: list.number , hash , list };
		}
		if ( !before ) throw this.wrong();
		return before;
	},

	// label gives the name of something that the owner and everybody else have, and fields what
	// it is tied to.
	label( { person } , what ) {
		return `${person ? "person" : "owner"}.${what}`;
	},

	fields( { person } , ...fields ) {
		return person ? [ person , ...fields ] : fields;
	},

	// unwrap opens the secret that is sealed to a holder. Anyone can seal to it, so the
	// secret has to be the one of the list.
	async unwrap( version , pair , { id , key } ) {
		const { list } = version;
		const secret = Crypt.openBox( pair , this.label( list , "key" ) , this.fields( list , list.key_number , id ) , Crypt.fromBase64( key ) );
		await this.checkSecret( version , secret );
		return secret;
	},

	async checkSecret( { list } , secret ) {
		const { publicKey } = await this.signer( secret );
		if ( Crypt.base64( publicKey ) !== list.sign ) throw this.wrong();
	},

	signer( secret ) {
		return Crypt.signer( Crypt.subkey( secret , "owner.sign" ) );
	},

	// Holders.

	// holder makes the keys of a passkey or the recovery key from its secret.
	async holder( kind , name , secret ) {
		const pair = Crypt.boxPair( Crypt.subkey( secret , "holder.box" ) );
		const { publicKey , key } = await Crypt.signer( Crypt.subkey( secret , "holder.sign" ) );
		const id = Crypt.uuidText( Crypt.subkey( secret , "holder.id" ).slice( 0 , 16 ) );
		return { id , kind , name , pair , box: pair.publicKey , sign: publicKey , key , anchor: Crypt.subkey( secret , "holder.anchor" ) };
	},

	async thisDevice( id , name = "current" ) {
		const saved = await Device.read( name );
		const { publicKey } = await Crypt.deviceBox( saved );
		return { id , kind: "device" , name: Device.name() , box: publicKey , sign: saved.sign };
	},

	// own gives what tells this browser's line in the list. The keys in it can be read by all
	// who are on it, so one of them could be in a line that somebody else opens.
	async own() {
		const saved = await Device.read();
		const box = Crypt.fingerprint( ( await Crypt.deviceBox( saved ) ).publicKey );
		return ( holder ) => holder.sign === Crypt.base64( saved.sign ) && holder.box === box;
	},

	// line is what the list says about a holder.
	line( { id , kind , name , box , sign } ) {
		return { id , kind , name , box: Crypt.fingerprint( box ) , sign: Crypt.base64( sign ) , added: new Date().toISOString() };
	},

	// record is what the host keeps for a holder: the sealed secret, and for one that
	// remembers nothing by itself, what it knows the host and the list by.
	record( { id , box , sign , anchor } , { number , hash , list } , secret ) {
		const record = { id , box: Crypt.base64( box ) , sign: Crypt.base64( sign ) };
		record.key = Crypt.base64( Crypt.sealBox( box , this.label( list , "key" ) , this.fields( list , list.key_number , id ) , secret ) );
		if ( anchor ) {
			const known = JSON.stringify( { host: Crypt.fingerprint( Transport.hostKey() ) , number , hash } );
			record.anchor = Crypt.base64( Crypt.seal( anchor , "owner.anchor" , [ id ] , Crypt.utf8( known ) ) );
		}
		return record;
	},

	// write makes the text of a list, its hash and its signature.
	async write( list , secret ) {
		const text = JSON.stringify( list );
		const { key } = await this.signer( secret );
		const signature = Crypt.base64( await Crypt.sign( key , this.label( list , "list" ) , [ text ] ) );
		return { text , signature , version: { number: list.number , hash: Crypt.hashText( text ) , list } };
	},

	// Changing the list.

	changed() {
		return new HostError( 412 , { code: "changed" , message: Text.get( "errors.changed" ) , source: "browser" } );
	},

	// save sends what `make` gives, unless that is nothing. If another device changed the
	// list first, it starts over from what is there now.
	async save( make , send = ( change ) => Transport.send( "owner.save" , change ) ) {
		for ( let left = this.TRIES; left > 0; left-- ) {
			const change = await make();
			if ( !change ) return Device.remember( this.version );
			const { next , secret , ...rest } = change;
			try {
				await send( { list: next.text , signature: next.signature , ...rest } );
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				await this.catchUp();
				continue;
			}
			this.accept( next.version , secret );
			await Device.remember( next.version );
			// What is kept has to go on from this list.
			this.read( next.version.number ).catch( ( error ) => console.warn( error ) );
			return;
		}
		throw this.changed();
	},

	// after gives the list that comes after the newest one, with other holders.
	after( holders ) {
		const { list , number , hash } = this.version;
		return { ...list , number: number + 1 , previous: hash , holders };
	},

	has( id ) {
		return this.version.list.holders.some( ( holder ) => holder.id === id );
	},

	// add puts one more holder on the list. Those of `moved` get to know the host anew.
	add( holder , moved = [] ) {
		return this.save( async () => {
			if ( this.has( holder.id ) ) return null;
			const { secret } = this;
			const next = await this.write( this.after( [ ...this.version.list.holders , this.line( holder ) ] ) , secret );
			return { next , secret , holders: [ holder , ...moved ].map( ( one ) => this.record( one , next.version , secret ) ) , accounts: [] };
		});
	},

	// takeOff takes this browser off the list. It wipes what it knows, so the others keep
	// the same secret.
	takeOff( id ) {
		return this.save( async () => {
			if ( !this.has( id ) ) return null;
			const { secret } = this;
			const next = await this.write( this.after( this.version.list.holders.filter( ( holder ) => holder.id !== id ) ) , secret );
			return { next , secret , holders: [] , accounts: [] };
		});
	},

	// renew takes others off the list: every device without a session, and whoever
	// `isLeaving` says. They have seen the secret, so everyone who stays gets a new one,
	// and each account gets new keys. A browser at an app's address had keys too and is on
	// no list, so the host says if one was removed, or `isDue` does. Accounts that come from somebody else
	// have their keys in `taken`, and `into` has the ones that stand for some of them. Then `send` saves it.
	async renew( isLeaving = () => false , added = [] , isDue = false , { taken , send , instances = [] , into } = {} ) {
		const before = this.version.list.key_number;
		const isOwn = await this.own();
		let [ lists , signed ] = [ null , null ];
		await this.save( async () => {
			lists = null;
			const found = await this.catchUp();
			const gone = new Set( found.holders.filter( ( holder ) => holder.gone ).map( ( { id } ) => id ) );
			const stays = ( holder ) => isOwn( holder ) || !gone.has( holder.id ) && !isLeaving( holder );
			const staying = this.version.list.holders.filter( stays );
			// It was done already, by another device or by a try whose answer got lost.
			const isOld = isDue && ( Boolean( send ) || this.version.list.key_number === before );
			if ( staying.length === this.version.list.holders.length && !found.is_due && !isOld ) return null;
			// What the accounts signed is signed again with the new keys.
			const keys = await this.believe( () => Keys.make( this.secret , found.accounts , this.version.list.key_number ) );
			// Some can come back from somebody else, with newer keys.
			const back = taken ?? await this.believe( () => Union.returned( found ) );
			if ( !taken ) for ( const one of back ) await Keys.add( keys , one.id , one.number , one.own );
			signed = await Renewing.before( keys );
			lists = await Granting.before( keys );
			return this.believe( () => this.renewFor( staying , added , { ...found , instances: [ ...found.instances ?? [] , ...instances ] } , back ) );
		} , send );
		if ( !lists ) return;
		if ( taken ) {
			const keys = new Map();
			for ( const one of taken ) await Keys.add( keys , one.id , one.number , one.own );
			signed = Renewing.join( signed , await Renewing.before( keys , true ) , into );
		}
		await Granting.renewed( lists , this.version.list.key_number );
		await Renewing.renewed( signed );
	},

	async renewFor( staying , added , found , taken = [] ) {
		const [ old , secret ] = [ this.secret , Crypt.random( 32 ) ];
		const list = this.after( [ ...staying , ...added.map( ( holder ) => this.line( holder ) ) ] );
		// Each key has a number of its own, whoever has the account.
		list.key_number = Math.max( list.key_number , ...taken.map( ( { number } ) => number ) ) + 1;
		list.sign = Crypt.base64( ( await this.signer( secret ) ).publicKey );
		const owner = list.person ? await this.newestOwner( found , list ) : null;
		// The old key says which one comes after it.
		const next = await this.write( list , old );
		const everyone = [ ...staying.map( ( line ) => this.keysOf( line , found.holders ) ) , ...added ];
		const holders = everyone.map( ( holder ) => this.record( holder , next.version , secret ) );

		const accounts = [];
		for ( const { id , number , key } of found.accounts ) {
			const own = Crypt.open( Crypt.subkey( old , "owner.accounts" ) , "account.key" , [ id , number ] , Crypt.fromBase64( key ) );
			accounts.push( { id , number , key: this.sealAccount( id , number , own , secret ) } );
			Crypt.wipe( own );
		}
		for ( const { id , number , own } of taken ) accounts.push( { id , number , key: this.sealAccount( id , number , own , secret ) } );
		for ( const id of new Set( accounts.map( ( one ) => one.id ) ) ) accounts.push( await this.account( id , list.key_number , secret ) );
		if ( !list.person ) return { next , secret , holders , accounts , ...await OwnerKey.anew( found , this.version , old , secret ) };
		const public_text = await PersonKey.after( this.version.list , found.public_texts , old , secret , list.key_number );
		return { next , secret , holders , accounts , public_text , ...owner && await OwnerKey.wants( found , owner ) && { wrap: OwnerKey.wrap( owner , list.person , list.key_number , secret ) } };
	},

	// newestOwner gives the owner's key as it is now and writes in a list that this person knows
	// it. It gives nothing if the key does not follow from the known one, because then nothing
	// is sealed to it.
	async newestOwner( found , list ) {
		try {
			const owner = await OwnerKey.follow( found.owner_texts , list.owner.hash );
			list.owner = { number: owner.number , hash: owner.hash };
			return owner;
		} catch ( error ) {
			console.error( error );
			return null;
		}
	},

	// followOwner seals the secret of this person for the newest owner key, if the owner wants that.
	followOwner() {
		return this.save( async () => {
			const found = await this.catchUp();
			const { secret } = this;
			const list = this.after( this.version.list.holders );
			const owner = await this.newestOwner( found , list );
			if ( !owner ) return null;
			const wants = await OwnerKey.wants( found , owner );
			if ( this.version.list.owner.hash === owner.hash && ( !wants || OwnerKey.has( found.wrap , owner , list.key_number ) ) ) return null;
			return { next: await this.write( list , secret ) , secret , holders: [] , accounts: [] , ...wants && { wrap: OwnerKey.wrap( owner , list.person , list.key_number , secret ) } };
		});
	},

	// trustOwner takes another owner key for right, because the person said so. It has to be the one
	// that they were shown.
	trustOwner( { hash } ) {
		return this.save( async () => {
			const found = await this.catchUp();
			const owner = OwnerKey.newestOf( found.owner_texts );
			if ( owner?.hash !== hash ) throw this.wrong();
			const { secret } = this;
			const list = { ...this.after( this.version.list.holders ) , owner: { number: owner.number , hash } };
			return { next: await this.write( list , secret ) , secret , holders: [] , accounts: [] , ...await OwnerKey.wants( found , owner ) && { wrap: OwnerKey.wrap( owner , list.person , list.key_number , secret ) } };
		});
	},

	// keysOf gives the whole keys of a holder. The host says what they are, and the list
	// says whether that is true. What a passkey or the recovery key knows the host by
	// stays as it is, because only they can write it.
	keysOf( line , holders ) {
		const box = Crypt.fromBase64( holders.find( ( { id } ) => id === line.id ).box );
		if ( Crypt.fingerprint( box ) !== line.box ) throw this.wrong();
		return { id: line.id , box , sign: Crypt.fromBase64( line.sign ) };
	},

	hasRecovery() {
		return this.version.list.holders.some( ( { kind } ) => kind === "recovery" );
	},

	// replaceRecovery makes another secret the recovery key. The one before ends, if there is
	// one.
	async replaceRecovery( secret ) {
		const next = await this.holder( "recovery" , Text.get( "recovery.name" ) , secret );
		if ( !this.hasRecovery() ) return this.add( next );
		return this.renew( ( { id , kind } ) => kind === "recovery" && id !== next.id , [ next ] );
	},

	// catchUp reads what other devices did to the list. There may be a new secret, which
	// this browser can open if it is still on the list.
	async catchUp( canBeOld = false ) {
		for ( ; ; ) {
			const known = this.version;
			if ( !known ) throw this.changed();
			const found = await this.read( known.number , canBeOld );
			const next = await this.believe( () => this.next( found , known ) );
			// Something else here got further in the meantime, so the answer is an old one.
			if ( this.version !== known ) continue;
			if ( !next ) {
				this.accept( null , null );
				throw this.changed();
			}
			this.accept( next.version , next.secret );
			this.found = found;
			// After a new start, the host cannot come with the older list again.
			if ( next.version !== known ) await Device.remember( next.version );
			return found;
		}
	},

	// next gives the newest list and the secret that goes with it, or nothing if this
	// browser is not on the list any more.
	async next( found , known ) {
		const { secret } = this;
		const version = await this.follow( found.versions , known );
		if ( version.number === known.number ) return { version: known , secret };
		if ( version.list.sign === known.list.sign ) return { version , secret };
		const saved = await Device.read();
		if ( !saved || found.holder?.id !== found.device ) return null;
		return { version , secret: await this.unwrap( version , await Crypt.deviceBox( saved ) , found.holder ) };
	},

	// Setup.

	// prepare makes the owner key, its first list and the keys of the accounts, and gives
	// what is sent. An owner who starts over has accounts, and their keys go on from a number.
	// The list is remembered first, so that this browser knows it even if the answer is lost.
	async prepare( recovery , key_number = 1 , accounts = [ Transport.newId() ] ) {
		const { device } = await Transport.send( "owner.read" );
		const holders = [ await this.thisDevice( device ) , await this.holder( "recovery" , Text.get( "recovery.name" ) , recovery ) ];
		const { change , version , secret } = await this.first( holders , accounts , { key_number } );
		await Device.remember( version );
		// The person just saved the recovery key of this list, so an earlier one with a higher number is over.
		await Firsts.keep( "devices" , "owner" , { number: version.number , hash: version.hash } );
		this.accept( version , secret );
		return change;
	},

	// first makes a secret with its first list. Whoever is not the owner says so in `whose`.
	async first( holders , accounts , { key_number = 1 , ...whose } ) {
		const secret = Crypt.random( 32 );
		const { publicKey } = await this.signer( secret );
		const list = { ...whose , number: 1 , previous: null , key_number , sign: Crypt.base64( publicKey ) , holders: holders.map( ( holder ) => this.line( holder ) ) };
		const { text , signature , version } = await this.write( list , secret );
		const change = { list: text , signature , holders: holders.map( ( holder ) => this.record( holder , version , secret ) ) , accounts: await Promise.all( accounts.map( ( id ) => this.account( id , key_number , secret ) ) ) };
		return { change , version , secret };
	},

	// account makes the secret of an account with one number, sealed for the owner, and
	// signs its public halves.
	async account( id , number , secret ) {
		const own = Crypt.random( 32 );
		const box = Crypt.boxPair( Crypt.subkey( own , "account.box" ) ).publicKey;
		const sign = ( await Crypt.signer( Crypt.subkey( own , "account.sign" ) ) ).publicKey;
		const text = JSON.stringify( { account: id , number , box: Crypt.base64( box ) , sign: Crypt.base64( sign ) } );
		const { key } = await this.signer( secret );
		const signature = Crypt.base64( await Crypt.sign( key , "account.public" , [ text ] ) );
		const sealed = this.sealAccount( id , number , own , secret );
		Crypt.wipe( own );
		return { id , number , key: sealed , public: text , signature };
	},

	sealAccount( id , number , own , secret ) {
		return Crypt.base64( Crypt.seal( Crypt.subkey( secret , "owner.accounts" ) , "account.key" , [ id , number ] , own ) );
	},

	// Getting in.

	// forLink gives a new link's own key, and what the host keeps for it: the secret and
	// the newest list, sealed so that only the link opens them.
	forLink() {
		const { id , key , sealed } = this.sealForLink( this.version , this.secret );
		return { key: Crypt.base64( key ) , input: { id , owner_key: Crypt.base64( sealed ) } };
	},

	sealForLink( { number , hash , list } , secret ) {
		const [ id , key ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const value = Crypt.join( secret , Crypt.number( number ) , Crypt.fromBase64( hash ) );
		const sealed = Crypt.seal( key , this.label( list , "link" ) , this.fields( list , id ) , value );
		Crypt.wipe( value );
		return { id , key , sealed };
	},

	// `isAllowed` looks at what the host says before anything of it is taken.
	enterWithLink( id , key , sealed , isAllowed = async () => {} ) {
		return this.enter( async ( found ) => {
			await isAllowed( found );
			const { versions } = found;
			const list = JSON.parse( versions[ 0 ].text );
			const value = Crypt.open( Crypt.fromBase64( key ) , this.label( list , "link" ) , this.fields( list , id ) , Crypt.fromBase64( sealed ) );
			const number = Number( new DataView( value.buffer , value.byteOffset ).getBigUint64( 32 ) );
			const version = await this.follow( versions.slice( number - 1 ) , { number , hash: Crypt.base64( value.slice( 40 ) ) } );
			const secret = value.slice( 0 , 32 );
			await this.checkSecret( version , secret );
			return { version , secret };
		});
	},

	// enterWithRestore is for a link by the owner, who is known by a hash in the link. Whoever has
	// one of the old devices, or a passkey or recovery key, is out after that.
	async enterWithRestore( id , { key , owner } , { owner_key , restores } ) {
		await this.enterWithLink( id , key , owner_key , async ( { owner_texts , versions } ) => {
			// The link says that it is one, so the host cannot keep that back and leave the others in.
			if ( !restores ) throw this.wrong();
			const { person , signature , ends } = restores;
			const { sign } = await OwnerKey.follow( owner_texts , owner );
			const fields = [ person , id , Crypt.hash( null , Crypt.fromBase64( owner_key ) ) , ends ];
			if ( JSON.parse( versions[ 0 ].text ).person !== person || !await Crypt.check( Crypt.fromBase64( sign ) , "person.restore" , fields , Crypt.fromBase64( signature ) ) ) throw this.wrong();
		});
		await this.renew( () => true , [] , true );
	},

	enterWithHolder( holder , isProved ) {
		return this.enter( async ( { versions , holder: found } ) => {
			if ( found?.id !== holder.id ) throw this.wrong();
			const anchor = Crypt.open( holder.anchor , "owner.anchor" , [ holder.id ] , Crypt.fromBase64( found.anchor ) );
			const known = JSON.parse( new TextDecoder().decode( anchor ) );
			const isMoved = known.host !== Crypt.fingerprint( Transport.hostKey() );
			if ( isMoved ) await this.allowMoved( isProved );
			const version = await this.follow( versions.slice( known.number - 1 ) , known );
			return { version , secret: await this.unwrap( version , holder.pair , found ) , moved: isMoved ? [ holder ] : [] };
		} , isProved );
	},

	// allowMoved is for a host with another key than this passkey or recovery key knows. That
	// is right after `host new-secret-key`, and then a link of the host said which key is the
	// new one. Without such a link nobody can tell.
	async allowMoved( isProved ) {
		if ( !isProved ) throw new HostError( 0 , { code: "host_moved" , message: Text.get( "errors.host_moved" ) , source: "browser" } );
		const text = Text.get( "moved.text" , { fingerprint: Crypt.fingerprint( Transport.hostKey() ) } );
		if ( !await Ask.show( Text.get( "moved.heading" ) , text , Text.get( "moved.yes" ) , Text.get( "moved.no" ) ) ) throw this.wrong();
	},

	// goesOn says whether a list came after one that this browser knew. A higher number is not enough:
	// a device that was removed can go on from before that, together with the host.
	async goesOn( versions , seen , version ) {
		try {
			return ( await this.follow( versions.slice( seen.number - 1 ) , seen ) ).hash === version.hash;
		} catch {
			return false;
		}
	},

	// allowOlder is for a list that did not come after what this browser saw before its last session ended.
	// Devices that were removed can be on it again.
	async allowOlder( { number , hash , list } ) {
		if ( !await Ask.show( Text.get( "older.heading" ) , Text.get( "older.text" ) , Text.get( "older.yes" ) , Text.get( "older.no" ) ) ) throw this.wrong();
		await Firsts.keep( "devices" , list.person ?? "owner" , { number , hash } );
	},

	// enter puts this browser on the list, right after it signed in. If anything the host
	// says is not right, or a host that nobody has proved yet does not get through this,
	// the browser forgets the host and is signed out.
	async enter( open , isProved = true ) {
		try {
			await Transport.restart();
			const found = await this.read( 1 );
			const { version , secret , moved = [] } = await this.believe( () => open( found ) );
			const seen = await Device.newestList( version.list );
			if ( seen && !await this.goesOn( found.versions , seen , version ) ) await this.allowOlder( version );
			this.accept( version , secret );
			await this.add( await this.thisDevice( found.device ) , moved );
		} catch ( error ) {
			if ( error.code === "owner_wrong" || !isProved ) await this.leave();
			throw error;
		}
	},

	// signOut leaves nothing in this browser. If it cannot take itself off the list, the
	// next start of another device does that.
	async signOut() {
		try {
			await this.open();
			if ( this.isOpen ) await this.takeOff( ( await this.read() ).device );
		} catch ( error ) {
			console.error( error );
		}
		try {
			await Transport.send( "session.sign_out" );
		} catch ( error ) {
			if ( error.code !== "not_signed_in" ) throw error;
		}
		await this.wipe();
	},

	// wipe leaves nothing in this browser, and nothing that opens without the host. With
	// `keepsWaiting`, what other people wrote here stays until they are back.
	async wipe( keepsWaiting = false ) {
		this.accept( null , null );
		this.opening = null;
		await Device.forget();
		await Docs.forget();
		if ( !keepsWaiting ) await Waiting.forget();
		Switch.forget();
		PushHere.forget();
		await SavedPages.forget();
	},

	async leave() {
		this.accept( null , null );
		await Transport.send( "session.sign_out" ).catch( ( error ) => console.error( error ) );
		await Docs.leave();
		await Device.forgetSession();
		Switch.forget();
		PushHere.forget();
		Transport.forget();
	},
};
