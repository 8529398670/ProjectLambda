// The owner key: one secret that opens the owner's own accounts, and the signed list
// of who holds it. The host keeps both and is not believed about either. Every list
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
		} );
		return this.opening;
	},

	async openHere() {
		const saved = await Device.read();
		// It has never been on a list, so there is nothing to open.
		if ( !saved?.list ) return;
		const found = await this.read( saved.list.number );
		await this.believe( async () => {
			const version = await this.follow( found.versions , saved.list );
			await Device.remember( version );
			if ( found.holder?.id !== found.device ) return;
			const pair = await Crypt.deviceBox( saved );
			this.accept( version , await this.unwrap( version , pair , found.holder ) );
			this.found = found;
		} );
		// Someone ended a device or a browser at an app's address, maybe with one that cannot make new keys. If that does
		// not work now, the next start tries again.
		if ( this.isOpen && ( found.is_due || found.holders.some( ( { gone } ) => gone ) ) ) {
			await this.renew().catch( ( error ) => console.error( error ) );
		}
	},

	read( from ) {
		return Transport.send( "owner.read" , { from } );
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
				const follows = list.number === before.number + 1 && list.previous === before.hash;
				const signer = Crypt.fromBase64( before.list.sign );
				if ( !follows || !await Crypt.check( signer , "owner.list" , [ text ] , Crypt.fromBase64( signature ) ) ) throw this.wrong();
			}
			before = { number: list.number , hash , list };
		}
		if ( !before ) throw this.wrong();
		return before;
	},

	// unwrap opens the secret that is sealed to a holder. Anyone can seal to it, so the
	// secret has to be the one of the list.
	async unwrap( version , pair , { id , key } ) {
		const secret = Crypt.openBox( pair , "owner.key" , [ version.list.key_number , id ] , Crypt.fromBase64( key ) );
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

	async thisDevice( id ) {
		const saved = await Device.read();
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
		record.key = Crypt.base64( Crypt.sealBox( box , "owner.key" , [ list.key_number , id ] , secret ) );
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
		const signature = Crypt.base64( await Crypt.sign( key , "owner.list" , [ text ] ) );
		return { text , signature , version: { number: list.number , hash: Crypt.hashText( text ) , list } };
	},

	// Changing the list.

	changed() {
		return new HostError( 412 , { code: "changed" , message: Text.get( "errors.changed" ) , source: "browser" } );
	},

	// save sends what `make` gives, unless that is nothing. If another device changed the
	// list first, it starts over from what is there now.
	async save( make ) {
		for ( let left = this.TRIES; left > 0; left-- ) {
			const change = await make();
			if ( !change ) return Device.remember( this.version );
			const { next , secret , holders , accounts } = change;
			try {
				await Transport.send( "owner.save" , { list: next.text , signature: next.signature , holders , accounts } );
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				await this.catchUp();
				continue;
			}
			this.accept( next.version , secret );
			return Device.remember( next.version );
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
		} );
	},

	// takeOff takes this browser off the list. It wipes what it knows, so the others keep
	// the same secret.
	takeOff( id ) {
		return this.save( async () => {
			if ( !this.has( id ) ) return null;
			const { secret } = this;
			const next = await this.write( this.after( this.version.list.holders.filter( ( holder ) => holder.id !== id ) ) , secret );
			return { next , secret , holders: [] , accounts: [] };
		} );
	},

	// renew takes others off the list: every device without a session, and whoever
	// `isLeaving` says. They have seen the secret, so everyone who stays gets a new one,
	// and each account gets new keys. A browser at an app's address had keys too and is on
	// no list, so the host says if one was removed, or `isDue` does.
	async renew( isLeaving = () => false , added = [] , isDue = false ) {
		const before = this.version.list.key_number;
		const isOwn = await this.own();
		return this.save( async () => {
			const found = await this.catchUp();
			const gone = new Set( found.holders.filter( ( holder ) => holder.gone ).map( ( { id } ) => id ) );
			const stays = ( holder ) => isOwn( holder ) || !gone.has( holder.id ) && !isLeaving( holder );
			const staying = this.version.list.holders.filter( stays );
			// It was done already, by another device or by a try whose answer got lost.
			const isOld = isDue && this.version.list.key_number === before;
			if ( staying.length === this.version.list.holders.length && !found.is_due && !isOld ) return null;
			return this.believe( () => this.renewFor( staying , added , found ) );
		} );
	},

	async renewFor( staying , added , found ) {
		const [ old , secret ] = [ this.secret , Crypt.random( 32 ) ];
		const list = this.after( [ ...staying , ...added.map( ( holder ) => this.line( holder ) ) ] );
		list.key_number++;
		list.sign = Crypt.base64( ( await this.signer( secret ) ).publicKey );
		// The old key says which one comes after it.
		const next = await this.write( list , old );
		const everyone = [ ...staying.map( ( line ) => this.keysOf( line , found.holders ) ) , ...added ];
		const holders = everyone.map( ( holder ) => this.record( holder , next.version , secret ) );

		const accounts = [];
		const newest = new Map();
		for ( const { id , number , key } of found.accounts ) {
			const own = Crypt.open( Crypt.subkey( old , "owner.accounts" ) , "account.key" , [ id , number ] , Crypt.fromBase64( key ) );
			accounts.push( { id , number , key: this.sealAccount( id , number , own , secret ) } );
			Crypt.wipe( own );
			newest.set( id , Math.max( number , newest.get( id ) ?? 0 ) );
		}
		for ( const [ id , number ] of newest ) accounts.push( await this.account( id , number + 1 , secret ) );
		return { next , secret , holders , accounts };
	},

	// keysOf gives the whole keys of a holder. The host says what they are, and the list
	// says whether that is true. What a passkey or the recovery key knows the host by
	// stays as it is, because only they can write it.
	keysOf( line , holders ) {
		const box = Crypt.fromBase64( holders.find( ( { id } ) => id === line.id ).box );
		if ( Crypt.fingerprint( box ) !== line.box ) throw this.wrong();
		return { id: line.id , box , sign: Crypt.fromBase64( line.sign ) };
	},

	// replaceRecovery makes another secret the recovery key. The one before ends.
	async replaceRecovery( secret ) {
		const next = await this.holder( "recovery" , Text.get( "recovery.name" ) , secret );
		return this.renew( ( { id , kind } ) => kind === "recovery" && id !== next.id , [ next ] );
	},

	// catchUp reads what other devices did to the list. There may be a new secret, which
	// this browser can open if it is still on the list.
	async catchUp() {
		for ( ; ; ) {
			const known = this.version;
			if ( !known ) throw this.changed();
			const found = await this.read( known.number );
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
		const secret = Crypt.random( 32 );
		const { publicKey } = await this.signer( secret );
		const holders = [ await this.thisDevice( device ) , await this.holder( "recovery" , Text.get( "recovery.name" ) , recovery ) ];
		const list = { number: 1 , previous: null , key_number , sign: Crypt.base64( publicKey ) , holders: holders.map( ( holder ) => this.line( holder ) ) };
		const { text , signature , version } = await this.write( list , secret );
		const change = { list: text , signature , holders: holders.map( ( holder ) => this.record( holder , version , secret ) ) , accounts: await Promise.all( accounts.map( ( id ) => this.account( id , key_number , secret ) ) ) };
		await Device.remember( version );
		this.accept( version , secret );
		return change;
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
		const [ id , key ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const value = Crypt.join( this.secret , Crypt.number( this.version.number ) , Crypt.fromBase64( this.version.hash ) );
		const sealed = Crypt.seal( key , "owner.link" , [ id ] , value );
		Crypt.wipe( value );
		return { key: Crypt.base64( key ) , input: { id , owner_key: Crypt.base64( sealed ) } };
	},

	enterWithLink( id , key , sealed ) {
		return this.enter( async ( { versions } ) => {
			const value = Crypt.open( Crypt.fromBase64( key ) , "owner.link" , [ id ] , Crypt.fromBase64( sealed ) );
			const number = Number( new DataView( value.buffer , value.byteOffset ).getBigUint64( 32 ) );
			const version = await this.follow( versions.slice( number - 1 ) , { number , hash: Crypt.base64( value.slice( 40 ) ) } );
			const secret = value.slice( 0 , 32 );
			await this.checkSecret( version , secret );
			return { version , secret };
		} );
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

	// enter puts this browser on the list, right after it signed in. If anything the host
	// says is not right, or a host that nobody has proved yet does not get through this,
	// the browser forgets the host and is signed out.
	async enter( open , isProved = true ) {
		try {
			await Transport.restart();
			const found = await this.read( 1 );
			const { version , secret , moved = [] } = await this.believe( () => open( found ) );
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
		this.accept( null , null );
		await Device.forget();
		await Docs.forget();
		Switch.forget();
	},

	async leave() {
		this.accept( null , null );
		await Transport.send( "session.sign_out" ).catch( ( error ) => console.error( error ) );
		await Device.forget();
		await Docs.forget();
		Switch.forget();
		Transport.forget();
	},
};
