// The files of a page. Each is sealed here in pieces, with a key of its own, before anything
// goes to the host. The page only ever has the whole file, as a Blob.
const Files = {
	COPIES: [ "small" , "medium" ],
	// How many pieces are on their way at once.
	AT_ONCE: 3,
	// For how long the same piece is sent or asked for again, in milliseconds.
	TRY_FOR: 180_000,
	WAIT: 500,
	LONGEST_WAIT: 8000,
	// When a part of a file that the browser does not give is asked for again, in milliseconds.
	READ_AGAIN: 1000,
	READ_TRIES: 8,
	// How often a doc is looked at again that others change at the same time.
	TRIES: 20,

	// The files that this tab is sending. A second one that is the same does not get mixed up
	// with it.
	sending: new Set(),
	// How many of them pages wait for.
	uploads: 0,
	// The last part of a file that is read, or was.
	reading: Promise.resolve(),

	// answer gives the envelope for a request of a page.
	async answer( page , { verb , input , action_id , idempotency_key , ...about } , tell , signal ) {
		const changes = [ "files.get" , "files.list" , "files.trash" ].includes( verb ) ? 0 : 1;
		const uploads = verb === "files.put" ? 1 : 0;
		Docs.writing += changes;
		this.uploads += uploads;
		// A file takes several requests, and what they change belongs together.
		const act = { part_of: action_id , ...about };
		try {
			if ( !Fields.isObject( input ) ) throw Docs.failure( 400 , "bad_request" , "The input must be an object." );
			const result = await this[ verb.slice( "files.".length ) ]( page , input , act , tell , signal );
			return { status: 200 , request_id: Transport.newId() , result };
		} catch ( error ) {
			// Each of these can go again. What was sent of a file is not sent twice.
			return Docs.failed( page , error , true );
		} finally {
			Docs.writing -= changes;
			this.uploads -= uploads;
		}
	},

	bad( file ) {
		return new HostError( 500 , { code: "bad_file" , message: "The host gave a file that is not right." , source: "host" , details: { file: String( file ) } } );
	},

	// ask uses a verb of the host and gives its result.
	async ask( page , verb , input , beside , act ) {
		return ( await this.send( page , verb , input , beside , act ) ).result;
	},

	// send does it again and again after what passes, and gives the whole envelope.
	async send( page , verb , input , beside , act ) {
		const request = { verb , input: Past.inputOf( page , verb , input ) , ...act , idempotency_key: Transport.newId() };
		// Only these are not the same when they are done twice.
		if ( ![ "files.delete" , "files.restore" , "files.purge" ].includes( verb ) ) delete request.idempotency_key;
		const uploads = [ "files.start" , "files.send" , "files.trim" , "files.finish" ].includes( verb );
		let end = Date.now() + this.TRY_FOR;
		for ( let tried = 0; ; tried++ ) {
			const envelope = await Page.send( page , request , beside );
			if ( !envelope.error ) return envelope;
			const wait = Math.max( ( envelope.error.retry_after ?? 0 ) * 1000 , Math.min( this.WAIT * 2 ** tried , this.LONGEST_WAIT ) * ( 0.75 + Math.random() / 2 ) );
			if ( !this.isPassing( envelope , tried ) || Date.now() + wait > end || !Page.isOpen( page ) ) throw new HostError( envelope.status , envelope.error );
			await new Promise( ( resolve ) => { setTimeout( resolve , wait ); } );
			if ( uploads && Away.isAway ) {
				await Away.until();
				end = Date.now() + this.TRY_FOR;
			}
		}
	},

	isPassing( { status , error: { code , source } } , tried ) {
		if ( source === "browser" ) return code === "unreachable" || code === "offline";
		// A piece can arrive broken.
		return status === 429 || status === 503 || code === "bad_file" && tried < 2;
	},

	// each does something for every number, a few at once. It ends once none of them runs any
	// more, also after one that failed.
	async each( numbers , work ) {
		const left = [ ...numbers ];
		const go = async () => {
			try {
				while ( left.length > 0 ) await work( left.shift() );
			} finally {
				left.length = 0;
			}
		};
		const ends = await Promise.allSettled( Array.from( { length: this.AT_ONCE } , go ) );
		const failed = ends.find( ( { status } ) => status === "rejected" );
		if ( failed ) throw failed.reason;
	},

	// The doc of a file.

	// place finds the doc that an input names, as the host has it now. `item` is null if the
	// host can read the doc.
	async place( page , input , writes ) {
		const collection = Docs.collection( page , input , writes );
		const id = Docs.checkId( Docs.text( input , "doc" ) , "doc" );
		const place = { collection , id , copy: Docs.copy( page , collection ) , item: null };
		if ( page.past && await Docs.isPlain( page , collection ) ) return place;
		if ( !writes && Away.isAway && Waiting.keeps( page , collection ) ) {
			if ( await Docs.isPlain( page , collection ) ) return place;
			await place.copy.open();
			place.item = place.copy.find( id )?.item ?? null;
			if ( !place.item ) throw Away.error();
			return place;
		}
		if ( await Docs.isPlain( page , collection ) ) {
			const { sealed } = await Docs.ask( page , "docs.get" , { collection: collection.name , id } );
			if ( !sealed ) {
				if ( writes ) await Docs.allow( page , collection );
				return place;
			}
			place.copy.hasSealed = true;
		}
		await this.lookAgain( page , place );
		if ( writes && !place.item ) await Docs.allow( page , collection );
		return place;
	},

	async lookAgain( page , place ) {
		const { collection , id , copy } = place;
		if ( page.past ) {
			const item = await Past.itemOf( page , collection , id );
			place.item = item.sealed ? item : null;
			return;
		}
		await Docs.fetch( page , collection , [ id ] );
		const doc = copy.find( id );
		if ( !doc ) throw Docs.noDoc();
		place.item = doc.item.sealed ? doc.item : null;
	},

	// keyOf opens the key of a file. For a doc that the host cannot read, only one counts that
	// the doc's own key leads to.
	keyOf( place , { id , key , file_key , older_keys } ) {
		try {
			const files = place.item && place.copy.filesKeysOf( place.item );
			if ( place.item ? !files[ older_keys ] : typeof file_key !== "string" ) throw new CannotOpen();
			const opened = place.item ? Crypt.open( files[ older_keys ] , "file.key" , [ place.item.uuid , id ] , Crypt.fromBase64( key ) ) : Crypt.fromBase64( file_key );
			if ( Crypt.fileId( opened ) !== id ) throw new CannotOpen();
			return opened;
		} catch ( error ) {
			if ( error instanceof HostError ) throw error;
			console.error( error );
			throw this.bad( id );
		}
	},

	// openAll opens several files of a doc. Another device can have given the doc a new key and
	// then attached one of them, so it looks at the doc again if one does not open.
	async openAll( page , place , items ) {
		try { return items.map( ( item ) => this.open( place , item ) ); } catch ( error ) {
			if ( !place.item || !( error instanceof HostError ) ) throw error;
		}
		await this.lookAgain( page , place );
		return items.map( ( item ) => this.open( place , item ) );
	},

	// open gives what is known of a file, and its key.
	open( place , item ) {
		const key = this.keyOf( place , item );
		try {
			const info = JSON.parse( new TextDecoder( "utf-8" , { fatal: true } ).decode( Crypt.open( key , "file.info" , [ item.id ] , Crypt.fromBase64( item.info ) ) ) );
			const isRight = Fields.isObject( info ) && typeof info.name === "string" && typeof info.type === "string" && info.size === item.size;
			if ( !isRight || !Number.isSafeInteger( item.size ) || !( Number.isSafeInteger( item.piece ) && item.piece > 0 ) ) throw new CannotOpen();
			return { item , key , info };
		} catch ( error ) {
			console.error( error );
			throw this.bad( item.id );
		}
	},

	sealInfo( key , id , info ) {
		return Crypt.base64( Crypt.seal( key , "file.info" , [ id ] , Crypt.utf8( JSON.stringify( info ) ) ) );
	},

	// find gives an open file by its UUID.
	async find( page , input , writes ) {
		const file = Docs.text( input , "file" );
		const item = await this.details( page , file );
		// The host may write an ID in another way than the page did.
		if ( item.id !== file.toLowerCase() ) throw this.bad( file );
		const collection = Docs.collection( page , item , writes );
		const place = { collection , id: Docs.checkId( Docs.text( item , "doc" ) , "doc" ) , copy: Docs.copy( page , collection ) , item: null };
		// Only the doc says whether the host may have the key.
		if ( typeof item.file_key !== "string" || !await Docs.isPlain( page , collection ) ) {
			await place.copy.open();
			const known = page.past ? null : place.copy.find( place.id )?.item;
			if ( known?.sealed || known && Away.isAway ) place.item = known.sealed ? known : null; else await this.lookAgain( page , place );
		}
		if ( writes && !place.item ) await Docs.allow( page , collection );
		if ( Waiting.keeps( page , collection ) && !Away.isAway ) Store.keep( "files" , this.nameOf( page , file ) , { item , instance: page.instance.id , at: Date.now() } );
		const [ opened ] = await this.openAll( page , place , [ item ] );
		return { ...opened , place };
	},

	nameOf( page , file ) {
		return `${page.me.id} ${file.toLowerCase()}`;
	},

	// patient does some work again once the host is there, if that is only being updated.
	async patient( work ) {
		try { return await work(); } catch ( error ) {
			if ( !( error instanceof HostError ) || !Away.isLost( error ) || !Away.isUpdating ) throw error;
			await Away.until( undefined , this.TRY_FOR );
			if ( Away.isAway ) throw error;
			return work();
		}
	},

	// details gives what the host said of a file last, if it is away.
	async details( page , file ) {
		const ask = () => this.ask( page , "files.details" , { file } );
		if ( page.past || page.link || page.isApart ) return ask();
		return this.patient( () => Kept.orElse( ask , async () => ( await Store.kept( "files" , this.nameOf( page , file ) ) )?.item ?? null ) );
	},

	// pieceOf gives a sealed piece from this browser, or from the host and keeps it. A piece never
	// changes, but it can be broken here.
	async pieceOf( page , id , number , isAgain ) {
		const kept = isAgain ? null : await Store.piece( id , number );
		if ( kept ) return kept;
		const { beside } = await this.patient( () => Away.race( () => this.send( page , "files.read" , { file: id , piece: number } , new Uint8Array() ) ) );
		await Store.keepPiece( id , number , beside );
		return beside;
	},

	// readerOf gives what gets the pieces of a file, if this browser may keep them. Large ones would
	// push out everything else.
	readerOf( page , { collection } , { item: { size } } ) {
		if ( page.past || !Waiting.keeps( page , collection ) || size > ( page.offline?.max_size ?? 0 ) / 4 ) return undefined;
		return ( id , number , isAgain ) => this.pieceOf( page , id , number , isAgain );
	},

	// show is what a page gets to know of a file.
	show( { collection , id } , { item , info } ) {
		return { id: item.id , name: info.name , type: info.type , size: info.size , collection: collection.name , doc: id , created_at: item.created_at , copies: Object.keys( item.copies ) };
	},

	// name takes the names that the host takes. It cannot check one that it cannot read.
	name( name ) {
		const isBad = typeof name !== "string" || !name.isWellFormed() || [ ...name ].length > 255 || name.trim() === "" || [ "." , ".." ].includes( name ) || /[\u0000-\u001f\u007f-\u009f/\\\u200e\u200f\u202a-\u202e\u2066-\u2069]/.test( name );
		if ( isBad ) throw Fields.wrong( "name" , "The name of a file has 1 to 255 letters and signs, and no slashes." );
		return name;
	},

	// type gives that of a Blob if it is one, without what can come after it.
	type( { type } ) {
		const plain = type.split( ";" )[ 0 ].trim();
		return plain.length <= 100 && /^[\w!#$&^.+-]+\/[\w!#$&^.+-]+$/.test( plain ) ? plain : "application/octet-stream";
	},

	// Sending.

	async put( page , input , act , tell , signal ) {
		const { file , copies = {} } = input;
		if ( !( file instanceof Blob ) ) throw Fields.wrong( "file" , "file must be a File or a Blob." );
		if ( !Fields.isObject( copies ) || Object.entries( copies ).some( ( [ name , copy ] ) => !this.COPIES.includes( name ) || !( copy instanceof Blob ) ) ) throw Fields.wrong( "copies" , "copies can have small and medium, each a Blob." );
		const isFile = file instanceof File;
		const info = { name: this.name( input.name ?? ( isFile ? file.name : "file" ) ) , type: this.type( file ) , size: file.size };
		// With this it can be known again after a break. Two others can be just as large.
		if ( isFile ) info.changed = file.lastModified;
		// The doc can still wait for the host itself.
		await Waiting.untilSaved( page , Docs.collection( page , input , true ).id , Docs.checkId( Docs.text( input , "doc" ) , "doc" ) , signal );
		const place = await this.place( page , input , true );
		const id = await this.upload( page , place , file , info , null , act , tell , signal );
		for ( const [ copy , blob ] of Object.entries( copies ) ) {
			try {
				const info = { name: copy , type: this.type( blob ) , size: blob.size , copy_of: id , copy };
				await this.upload( page , place , blob , info , { copy_of: id , copy } , act , () => {} , signal );
			} catch ( error ) {
				if ( !( error instanceof HostError ) ) throw error;
				// The file itself is there, and whoever wants a small one gets that.
				console.warn( "A small copy was not saved:" , error );
			}
		}
		return this.show( place , await this.find( page , { file: id } , false ) );
	},

	// upload sends a whole file and gives its UUID. If this is a file that was begun before, it
	// goes on with that.
	async upload( page , place , blob , info , copy , act , tell , signal ) {
		const file = !copy && await this.goOn( page , place , info ) || await this.start( page , place , info , copy , act );
		return this.sendAll( page , file , blob , info , act , tell , signal );
	},

	// bring sends a file that had this key before, and so gets the same ID.
	async bring( page , place , blob , info , copy , key , act ) {
		const file = await this.start( page , place , info , copy , act , key.slice() );
		return this.sendAll( page , file , blob , info , act , () => {} , new AbortController().signal );
	},

	async sendAll( page , file , blob , info , act , tell , signal ) {
		const { id , key , piece } = file;
		this.sending.add( id );
		// A page that is closed did not mean to stop, and can go on with it later.
		const isStopped = () => signal.reason === Frame.ASKED;
		const stopIfAsked = () => { if ( isStopped() ) throw Docs.failure( 400 , "stopped" , "The page stopped sending this file." ); };
		try {
			const arrived = new Set( file.arrived );
			const sizeOf = ( number ) => Math.min( piece , blob.size - number * piece );
			let sent = [ ...arrived ].reduce( ( sum , number ) => sum + sizeOf( number ) , 0 );
			tell( { sent , size: blob.size } );
			const missing = Array.from( { length: Math.ceil( blob.size / piece ) } , ( _ , number ) => number ).filter( ( number ) => !arrived.has( number ) );
			await this.each( missing , async ( number ) => {
				stopIfAsked();
				if ( !Page.isOpen( page ) ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
				const sealed = Crypt.seal( key , "file.piece" , [ id , number ] , await this.bytesOf( blob.slice( number * piece , ( number + 1 ) * piece ) ) );
				await this.ask( page , "files.send" , { file: id , piece: number , hash: Crypt.hashBytes( sealed ) } , sealed );
				sent += sizeOf( number );
				tell( { sent , size: blob.size } );
			});
			stopIfAsked();
			await this.ask( page , "files.finish" , { file: id } , undefined , act );
			return id;
		} catch ( error ) {
			// Nobody can go on with this one, or wants to.
			if ( info.changed === undefined || isStopped() ) this.ask( page , "files.cancel" , { file: id } ).catch( () => {} );
			throw error;
		} finally {
			this.sending.delete( id );
			Crypt.wipe( key );
		}
	},

	// grow begins a file whose size nobody knows yet, such as a recording, with the most that it can
	// have. What is pushed goes to the host as soon as a piece is full. `finish` gives what is known of
	// the file, or fails if not all of it arrived.
	grow( page , { name , type , most , ...input } , act ) {
		const isStopped = () => file === "stopped";
		let [ file , place , rest , size , number ] = [ null , null , new Blob( [] ) , 0 , 0 ];
		const info = { name , type: this.type( { type } ) , size: most };
		this.uploads++;
		const send = async ( blob ) => {
			const sealed = Crypt.seal( file.key , "file.piece" , [ file.id , number ] , await this.bytesOf( blob ) );
			await this.ask( page , "files.send" , { file: file.id , piece: number , hash: Crypt.hashBytes( sealed ) } , sealed );
			number++;
		};
		let turn = ( async () => {
			await Waiting.untilSaved( page , Docs.collection( page , input , true ).id , input.doc );
			place = await this.place( page , input , true );
			file = await this.start( page , place , info , null , act );
		})();
		const next = ( work ) => {
			turn = turn.then( () => { if ( !isStopped() ) return work(); } );
			// Whoever finishes it hears of it.
			turn.catch( () => {} );
			return turn;
		};
		turn.catch( () => {} );
		const end = () => {
			if ( isStopped() ) return;
			if ( file ) Crypt.wipe( file.key );
			file = "stopped";
			this.uploads--;
		};
		const drop = () => {
			if ( file && !isStopped() ) this.ask( page , "files.cancel" , { file: file.id } ).catch( () => {} );
			end();
		};
		return {
			push: ( blob ) => {
				next( async () => {
					rest = new Blob( [ rest , blob ] );
					size += blob.size;
					while ( rest.size > file.piece ) {
						await send( rest.slice( 0 , file.piece ) );
						rest = rest.slice( file.piece );
					}
				});
			},
			cancel: () => { next( drop ).catch( end ); },
			finish: async () => {
				try {
					await next( async () => {
						await this.ask( page , "files.trim" , { file: file.id , size , info: this.sealInfo( file.key , file.id , { ...info , size } ) } );
						if ( rest.size > 0 ) await send( rest );
						await this.ask( page , "files.finish" , { file: file.id } , undefined , act );
					});
					const { id } = file;
					end();
					return this.show( place , await this.find( page , { file: id } , false ) );
				} catch ( error ) {
					drop();
					throw error;
				}
			},
		};
	},

	// bytesOf reads a part of a file. One that was moved or changed meanwhile cannot be read.
	// They take turns, because Firefox gets stuck more often when it reads several at once.
	async bytesOf( blob ) {
		const bytes = this.reading.then( () => this.read( blob ) );
		this.reading = bytes.catch( () => {} );
		try {
			return new Uint8Array( await bytes );
		} catch {
			throw new HostError( 400 , { code: "bad_file" , message: "The browser cannot read this file any more." , source: "browser" } );
		}
	},

	// read asks again if nothing comes. Firefox sometimes never answers for a part of a page's
	// file, and gives it at once when it is asked a second time. The first answer counts, so a
	// slow disk is no problem.
	read( blob ) {
		return new Promise( ( resolve , reject ) => {
			let timer;
			const go = ( tried ) => {
				if ( tried === this.READ_TRIES ) { reject( new Error( "The browser does not give this file." ) ); return; }
				timer = setTimeout( go , this.READ_AGAIN * 2 ** tried , tried + 1 );
				blob.arrayBuffer().then( resolve , reject ).finally( () => clearTimeout( timer ) );
			};
			go( 0 );
		});
	},

	// goOn finds the file among those of the doc that were begun and never finished.
	async goOn( page , place , info ) {
		if ( info.changed === undefined ) return null;
		// What a removed device can open is sent anew.
		if ( this.isOld( place ) ) return null;
		const { items } = await this.listOf( page , place , true );
		for ( const item of items ) {
			let opened;
			// One of those is no reason to not send this one.
			try { opened = this.open( place , item ); } catch { continue; }
			const isIt = !this.sending.has( item.id ) && [ "name" , "type" , "size" , "changed" ].every( ( name ) => opened.info[ name ] === info[ name ] );
			if ( !isIt ) continue;
			try {
				return { ...await this.ask( page , "files.arrived" , { file: item.id } ) , id: item.id , key: opened.key , piece: item.piece };
			} catch ( error ) {
				// It is gone, or another tab has just finished it.
				if ( error.code !== "no_file" ) throw error;
			}
		}
		return null;
	},

	// start begins a new file.
	async start( page , place , info , copy , act , key = Crypt.random( 32 ) ) {
		const id = Crypt.fileId( key );
		const { collection , id: doc } = place;
		const input = { collection: collection.name , doc , id , size: info.size , info: this.sealInfo( key , id , info ) , ...copy };
		// One change after the other, so that a doc does not get two keys for its files.
		return Docs.inTurn( [ place ] , async () => {
			for ( let left = this.TRIES; ; left-- ) {
				try {
					await this.renew( page , place , act );
					const more = place.item ? this.wrap( place , id , key ) : { file_key: Crypt.base64( key ) };
					const { piece , arrived } = await this.ask( page , "files.start" , { ...input , ...more } );
					if ( !( Number.isSafeInteger( piece ) && piece > 0 ) ) throw this.bad( id );
					if ( place.item ) this.keep( place );
					return { id , key , piece , arrived };
				} catch ( error ) {
					if ( error.code !== "changed" || left === 0 ) throw error;
					if ( error.details.key_number ) await place.copy.open( true );
					await this.lookAgain( page , place );
				}
			}
		});
	},

	// renew gives the doc a new key if the account got one since the last change. A device that
	// was removed knows the one that the doc has, and has to open nothing that is new.
	async renew( page , place , act ) {
		const { collection , id , item , copy } = place;
		if ( !this.isOld( place ) ) return;
		await Docs.write( page , [ { verb: "docs.set" , input: { fields: {} } , collection , isNew: false , id , base: null , create: false } ] , { ...act , action_id: Transport.newId() } );
		place.item = copy.find( id )?.item ?? item;
	},

	isOld( { item , copy } ) {
		if ( !item ) return false;
		// What a list has a new secret for, or the account.
		return item.list ? item.list.secret < copy.lists.newest( item.list.id ).secret.number : item.sealed.key_number < copy.keys.newest;
	},

	// wrap seals the key of a new file for those who can open the doc.
	wrap( { item , copy } , id , key ) {
		const keys = copy.filesKeysOf( item );
		const wrapped = { key: Crypt.base64( Crypt.seal( keys.at( -1 ) , "file.key" , [ item.uuid , id ] , key ) ) , revision: item.revision };
		Crypt.wipe( ...keys );
		return wrapped;
	},

	// keep notes that a doc has new files, unless it changed since.
	keep( place ) {
		const { copy , item } = place;
		if ( item.sealed.new_files ) return;
		place.item = { ...item , sealed: { ...item.sealed , new_files: true } };
		const known = copy.docs.get( item.uuid )?.item;
		if ( known?.revision !== item.revision || known.sealed.new_files ) return;
		copy.put( place.item );
		copy.saveNew();
	},

	// Everything else.

	async get( page , input ) {
		const { size = null } = input;
		if ( size !== null && !this.COPIES.includes( size ) ) throw Fields.wrong( "size" , "size can be small or medium." );
		const file = await this.find( page , input , false );
		const found = size !== null && Object.hasOwn( file.item.copies , size ) ? ( await this.openAll( page , file.place , [ file.item.copies[ size ] ] ) )[ 0 ] : file;
		const isCopy = found !== file;
		if ( isCopy && ( found.info.copy_of !== file.item.id || found.info.copy !== size ) ) throw this.bad( file.item.id );
		return { ...this.show( file.place , file ) , blob: await this.whole( page , found , this.readerOf( page , file.place , found ) ) , copy: isCopy ? size : null };
	},

	// whole puts the pieces of an open file together. `read` gets a sealed one from somewhere else
	// than the page's docs.
	async whole( page , { item: { id , piece , size } , key , info } , read ) {
		const parts = [];
		await this.each( Array.from( { length: Math.ceil( size / piece ) } , ( _ , number ) => number ) , async ( number ) => {
			if ( !Page.isOpen( page ) ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
			const bytes = await this.piece( page , id , key , number , read );
			if ( bytes.length !== Math.min( piece , size - number * piece ) ) throw this.bad( id );
			// The browser can put a Blob on the disk.
			parts[ number ] = new Blob( [ bytes ] );
		});
		return new Blob( parts , { type: info.type } );
	},

	// piece gets one piece and opens it. It asks a second time for one that does not open, in
	// case it broke on the way.
	async piece( page , id , key , number , read = async () => ( await this.send( page , "files.read" , { file: id , piece: number } , new Uint8Array() ) ).beside ) {
		for ( let isLast = false; ; isLast = true ) {
			// The bytes come beside the envelope, not in it.
			const beside = await read( id , number , isLast );
			try { return Crypt.open( key , "file.piece" , [ id , number ] , beside ); } catch ( error ) {
				if ( isLast ) { console.error( error ); throw this.bad( id ); }
			}
		}
	},

	async listOf( page , { collection , id } , unfinished ) {
		const items = [];
		let after;
		do {
			const part = await this.ask( page , "files.list" , { collection: collection.name , doc: id , unfinished , after } );
			items.push( ...part.items );
			if ( part.after !== undefined && !( part.after > ( after ?? "" ) ) ) throw this.bad( part.after );
			after = part.after;
		} while ( after );
		return { items };
	},

	async list( page , input ) {
		const place = await this.place( page , input , false );
		const ask = () => this.listOf( page , place , false );
		const isKept = !page.past && Waiting.keeps( page , place.collection );
		const { items } = await ( isKept ? this.patient( () => Kept.ask( `files ${page.me.id} ${place.collection.id} ${place.id}` , ask ) ) : ask() );
		items.sort( ( one , other ) => Fields.compareTexts( one.created_at , other.created_at ) || Fields.compareTexts( one.id , other.id ) );
		const opened = await this.openAll( page , place , items );
		return { items: opened.map( ( one ) => this.show( place , one ) ) };
	},

	async rename( page , input , act ) {
		const name = this.name( input.name );
		const file = await this.find( page , input , true );
		file.info.name = name;
		await this.ask( page , "files.rename" , { file: file.item.id , info: this.sealInfo( file.key , file.item.id , file.info ) } , undefined , act );
		return this.show( file.place , file );
	},

	async delete( page , input , act ) {
		return this.ask( page , "files.delete" , { file: Docs.text( input , "file" ) , for_good: input.for_good } , undefined , act );
	},

	async restore( page , input , act ) {
		return this.ask( page , "files.restore" , { file: Docs.text( input , "file" ) } , undefined , act );
	},

	async purge( page , { file , collection , all } ) {
		return this.ask( page , "files.purge" , { file , collection , all } );
	},

	// trash gives the files of a collection that were deleted by themselves.
	async trash( page , input ) {
		const collection = Docs.collection( page , input );
		if ( page.past ) return { items: [] };
		const items = [];
		let cursor;
		do {
			const part = await this.ask( page , "files.trash" , { collection: collection.name , cursor } );
			items.push( ...part.items );
			cursor = part.next;
		} while ( cursor );
		const copy = Docs.copy( page , collection );
		const isPlain = await Docs.isPlain( page , collection );
		const shown = [];
		for ( const [ doc , files ] of Map.groupBy( items , ( { doc } ) => doc ) ) {
			const place = { collection , id: Docs.checkId( doc , "doc" ) , copy , item: null };
			if ( !isPlain || files.some( ( { file_key } ) => typeof file_key !== "string" ) ) {
				try { await this.lookAgain( page , place ); } catch ( error ) {
					// The doc went meanwhile, and its files with it.
					if ( error.code !== "not_found" ) throw error;
					continue;
				}
			}
			for ( const file of await this.openAll( page , place , files ) ) shown.push( { ...this.show( place , file ) , deleted: file.item.deleted } );
		}
		shown.sort( ( one , other ) => Fields.compareTexts( other.deleted.at , one.deleted.at ) );
		return { items: shown };
	},
};
