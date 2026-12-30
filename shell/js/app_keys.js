// What a browser at an app's own address opens docs with. It never has the owner secret,
// only the keys that the app's pages need. The host keeps them, sealed with a key that
// only this browser has.
const AppKeys = {
	loading: null,

	// At the host's own address.

	// gather makes the keys for the accounts and collections that the host names. The list
	// goes along, so that nobody can show an older one there.
	async gather( accounts ) {
		await Owner.catchUp();
		const { number , hash , list } = Owner.version;
		const keys = { key_number: list.key_number , list: { number , hash , person: list.person ?? "owner" } , accounts: [] };
		for ( const { id , collections } of accounts ) {
			const { all } = await Keys.of( id );
			const subkey = ( { own } , ...of ) => Crypt.base64( Crypt.subkey( own , ...of ) );
			keys.accounts.push( { id , keys: [ ...all ].map( ( [ number , key ] ) => ( {
				number,
				box: subkey( key , "account.box" ),
				sign: subkey( key , "account.sign" ),
				collections: Object.fromEntries( collections.map( ( one ) => [ one , subkey( key , "account.collection" , one ) ] ) ),
			}))});
		}
		return keys;
	},

	// At the app's address.

	// save gives the host the keys that came with a pass or a link, sealed.
	async save( { session , app } , keys ) {
		const lock = await Crypt.appKeysLock( await Device.read() );
		const sealed = Crypt.seal( lock , "app.keys" , [ session , app ] , Crypt.utf8( JSON.stringify( keys ) ) );
		await Transport.send( "app_keys.save" , { app_keys: Crypt.base64( sealed ) } );
		await Device.take( keys.list );
		this.forget();
	},

	// of gives the keys of an account, as Keys.of does. With `fresh` it asks the host
	// whether there are newer ones first.
	async of( account , fresh ) {
		if ( fresh ) this.forget();
		this.loading ??= this.load().catch( ( error ) => {
			this.loading = null;
			throw error;
		});
		const found = await this.loading;
		if ( !found ) throw await this.missing( false );
		if ( !found.isNewest || !found.accounts.has( account ) ) throw await this.missing();
		return found.accounts.get( account );
	},

	// forLink is what Owner.forLink is, for this app alone. It gives nothing without the newest keys.
	async forLink() {
		this.forget();
		const found = await this.load();
		return found?.isNewest ? this.sealForLink( ( await Device.read() ).app , found.keys ) : null;
	},

	sealForLink( app , keys ) {
		const [ id , key ] = [ Transport.newId() , Crypt.random( 32 ) ];
		const sealed = Crypt.seal( key , "app.link" , [ id , app ] , Crypt.utf8( JSON.stringify( keys ) ) );
		return { key: Crypt.base64( key ) , input: { id , app_keys: Crypt.base64( sealed ) } };
	},

	async version() {
		return ( await this.loading ).version;
	},

	// load gives nothing if this browser never got any.
	async load() {
		const saved = await Device.read();
		const { app , session , app_keys } = await Kept.ask( "app_keys" , () => Transport.send( "app_keys.read" ) );
		if ( !app_keys || !saved?.list ) return null;
		return Owner.believe( async () => {
			if ( app !== saved.app ) throw Owner.wrong();
			const lock = await Crypt.appKeysLock( saved );
			const keys = JSON.parse( new TextDecoder().decode( Crypt.open( lock , "app.keys" , [ session , app ] , Crypt.fromBase64( app_keys ) ) ) );
			const version = await Owner.follow( ( await Owner.read( saved.list.number , true ) ).versions , saved.list );
			await Device.remember( version );
			const accounts = await this.unpack( keys );
			const numbers = [ keys.key_number , ...[ ...accounts.values() ].map( ( { newest } ) => newest ) ];
			return { isNewest: numbers.every( ( number ) => number === version.list.key_number ) , accounts , version , keys };
		});
	},

	// unpack gives each account in the form that Keys.make has.
	async unpack( { accounts } ) {
		const found = new Map();
		for ( const { id , keys } of accounts ) {
			const all = new Map();
			for ( const { number , box , sign , collections } of keys ) {
				const { publicKey , key: signer } = await Crypt.signer( Crypt.fromBase64( sign ) );
				const opened = Object.entries( collections ).map( ( [ one , key ] ) => [ one , Crypt.fromBase64( key ) ] );
				all.set( number , { own: null , signer , sign: publicKey , box: Crypt.boxPair( Crypt.fromBase64( box ) ) , collections: new Map( opened ) } );
			}
			found.set( id , { newest: Math.max( ...all.keys() ) , all } );
		}
		return found;
	},

	// missing is for a browser that does not have the keys it needs. If it had some, there
	// are newer ones, or the app has more collections now. Then it gets another pass by
	// itself, unless it came in with a link. With a change that is not saved, or if it has just
	// been there, it stays and says so. Then it stays until the person goes on, also when this is
	// asked again after the save has failed.
	async missing( hadSome = true ) {
		// The host has to give them, and nobody can ask it now.
		if ( Away.isAway || Kept.isClosed ) throw Away.error();
		const isLink = ( await Device.read() )?.by === "link";
		const leave = ( isPressed ) => {
			if ( hadSome && !isLink && ( isPressed || !Pass.isTried ) ) {
				if ( isPressed ) Page.close();
				return Pass.go();
			}
			Page.close();
			const why = hadSome ? "renewed" : "closed";
			return Pass.show( isLink ? "link" : why );
		};
		if ( Page.current && ( Pass.held || Docs.writing > 0 || Frame.hasUnsaved ) ) Pass.hold( () => leave( true ) ); else await leave( false );
		return Keys.closed();
	},

	forget() {
		this.loading = null;
	},
};
