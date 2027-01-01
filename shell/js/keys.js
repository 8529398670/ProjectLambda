// The keys of the owner's own account, which open, seal and sign its docs. The host keeps
// them sealed with the owner key.
const Keys = {
	// What the host last gave, and the keys that came out of it.
	from: null,
	made: null,

	// of gives { newest , all } with every key of an account by its number. With `fresh`
	// it asks the host for newer ones first.
	async of( account , fresh = false ) {
		if ( Shell.main ) return AppKeys.of( account , fresh );
		await Owner.open();
		if ( !Owner.isOpen ) throw this.closed();
		if ( fresh || !Owner.found ) await Owner.catchUp( !fresh );
		if ( this.from !== Owner.found ) {
			this.from = Owner.found;
			this.made = Owner.believe( () => this.make( Owner.secret , Owner.found.accounts , Owner.version.list.key_number ) );
		}
		const found = ( await this.made ).get( account );
		if ( !found ) {
			if ( fresh ) throw Owner.wrong();
			// Somebody can have added this account while the shell was open.
			await Owner.catchUp();
			await Owner.giveKeys();
			return this.of( account , true );
		}
		return found;
	},

	// version gives the list of devices that this browser knows whoever has an account by.
	async version( account ) {
		await this.of( account );
		return Shell.main ? AppKeys.version() : Owner.version;
	},

	closed() {
		return new HostError( 403 , { code: "docs_closed" , message: "This device cannot open docs yet." , source: "host" } );
	},

	// make opens the keys. Every account gets a new one along with each new owner key, so
	// the host cannot leave out the newest.
	async make( secret , sealed , newest ) {
		const accounts = new Map();
		const lock = Crypt.subkey( secret , "owner.accounts" );
		for ( const { id , number , key } of sealed ) {
			await this.add( accounts , id , number , Crypt.open( lock , "account.key" , [ id , number ] , Crypt.fromBase64( key ) ) );
		}
		if ( [ ...accounts.values() ].some( ( account ) => account.newest !== newest ) ) throw Owner.wrong();
		return accounts;
	},

	// add puts one key of an account to those that are open.
	async add( accounts , id , number , own ) {
		const { publicKey , key: signer } = await Crypt.signer( Crypt.subkey( own , "account.sign" ) );
		const account = accounts.get( id ) ?? { newest: 0 , all: new Map() };
		account.all.set( number , { own , signer , sign: publicKey , collections: new Map() } );
		account.newest = Math.max( account.newest , number );
		accounts.set( id , account );
	},

	// forCollection gives what the keys of a collection's docs are sealed with.
	forCollection( key , collection ) {
		if ( !key.collections.has( collection ) && !key.own ) {
			AppKeys.missing().catch( ( error ) => console.error( error ) );
			throw this.closed();
		}
		if ( !key.collections.has( collection ) ) key.collections.set( collection , Crypt.subkey( key.own , "account.collection" , collection ) );
		return key.collections.get( collection );
	},

	// boxOf gives the pair that a lambda seals the keys of new docs to.
	boxOf( key ) {
		key.box ??= Crypt.boxPair( Crypt.subkey( key.own , "account.box" ) );
		return key.box;
	},

	forget() {
		Object.assign( this , { from: null , made: null } );
		AppKeys.forget();
		Trust.forget();
		Granting.forget();
		Firsts.forget();
		Shared.forget();
		Picks.forget();
	},
};
