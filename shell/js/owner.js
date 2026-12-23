// The owner key: one secret that opens the owner's own accounts, and the signed list
// of who holds it. The host keeps both and is not believed about either. Every list
// has to follow from one that this browser, a link, a passkey or the recovery key knew
// before.
const Owner = {
	// The secret, while the shell is open. It is never saved in the browser.
	secret: null,
	// The newest list: its number, the hash of its text, and what it says.
	version: null,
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
		} );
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

	// add puts one more holder on the list. If another device changed it first, it
	// starts over from what is there now.
	async add( holder ) {
		for ( let left = this.TRIES; left > 0; left-- ) {
			const { version , secret } = this;
			if ( version.list.holders.some( ( { id } ) => id === holder.id ) ) return Device.remember( version );
			const list = { ...version.list , number: version.number + 1 , previous: version.hash , holders: [ ...version.list.holders , this.line( holder ) ] };
			const next = await this.write( list , secret );
			const change = { list: next.text , signature: next.signature , holders: [ this.record( holder , next.version , secret ) ] , accounts: [] };
			try {
				await Transport.send( "owner.save" , change );
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				await this.catchUp();
				continue;
			}
			this.version = next.version;
			return Device.remember( next.version );
		}
		throw new HostError( 412 , { code: "changed" , message: Text.get( "errors.unreachable" ) , source: "browser" } );
	},

	// catchUp reads what other devices did to the list.
	async catchUp() {
		const { versions } = await this.read( this.version.number );
		await this.believe( async () => {
			const version = await this.follow( versions , this.version );
			await this.checkSecret( version , this.secret );
			this.version = version;
		} );
	},

	// Setup.

	// prepare makes the owner key, its first list and the first account's keys, and
	// gives what setup sends. The list is remembered first, so that this browser knows
	// it even if the answer is lost.
	async prepare( recovery ) {
		const { device } = await Transport.send( "owner.read" );
		const secret = Crypt.random( 32 );
		const { publicKey } = await this.signer( secret );
		const holders = [ await this.thisDevice( device ) , await this.holder( "recovery" , Text.get( "recovery.name" ) , recovery ) ];
		const list = { number: 1 , previous: null , key_number: 1 , sign: Crypt.base64( publicKey ) , holders: holders.map( ( holder ) => this.line( holder ) ) };
		const { text , signature , version } = await this.write( list , secret );
		const change = { list: text , signature , holders: holders.map( ( holder ) => this.record( holder , version , secret ) ) , accounts: [ await this.account( Transport.newId() , 1 , secret ) ] };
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
		const sealed = Crypt.seal( Crypt.subkey( secret , "owner.accounts" ) , "account.key" , [ id , number ] , own );
		Crypt.wipe( own );
		return { id , number , key: Crypt.base64( sealed ) , public: text , signature };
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
			if ( known.host !== Crypt.fingerprint( Transport.hostKey() ) ) throw this.wrong();
			const version = await this.follow( versions.slice( known.number - 1 ) , known );
			return { version , secret: await this.unwrap( version , holder.pair , found ) };
		} , isProved );
	},

	// enter puts this browser on the list, right after it signed in. If anything the host
	// says is not right, or a host that nobody has proved yet does not get through this,
	// the browser forgets the host and is signed out.
	async enter( open , isProved = true ) {
		try {
			await Transport.restart();
			const found = await this.read( 1 );
			const { version , secret } = await this.believe( () => open( found ) );
			this.accept( version , secret );
			await this.add( await this.thisDevice( found.device ) );
		} catch ( error ) {
			if ( error.code === "owner_wrong" || !isProved ) await this.leave();
			throw error;
		}
	},

	async leave() {
		this.accept( null , null );
		await Transport.send( "session.sign_out" ).catch( ( error ) => console.error( error ) );
		await Device.forget();
		Transport.forget();
	},
};
