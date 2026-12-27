// Saves docs that come out of a file, with their attached files, as if a page had made them. So
// it can be undone in the app. All of it can be done again after a break.
const Arriving = {
	// How often a file gets another key because its ID belongs to something else here.
	TRIES: 10,

	// use does something with docs and gives its result.
	async use( page , verb , input , act ) {
		const { result , envelope } = await Docs.run( page , { verb , input , ...act } );
		if ( envelope?.error ) throw new HostError( envelope.status , envelope.error );
		return result ?? envelope.result;
	},

	// copyOf gives the ID of the second one if both stay. It is the same each time.
	copyOf( id , from ) {
		return `${id.length > 100 ? Crypt.shortHash( id ) : id}-${from.slice( 0 , 8 )}`;
	},

	// save saves one doc. `choice` says what happens if there is another one: "here" leaves
	// that, "file" puts this one in its place, and "both" gives this one another ID. `from` is
	// the ID of the import. With `is_same`, only files can be missing. `list` is the one here that a
	// new doc goes under.
	async save( page , name , { id , list , data , files , delete_at , is_clash , is_same = false } , choice , from , act ) {
		if ( is_clash && choice === "here" ) return;
		if ( is_clash && choice === "both" ) id = this.copyOf( id , from );
		const collection = page.collections.find( ( one ) => one.name === name );
		if ( !is_same ) await this.put( page , name , id , data , act );
		if ( list && !is_same && ( !is_clash || choice === "both" ) ) await Placing.share( page , collection , id , list , act );
		if ( !is_same && delete_at && Date.parse( delete_at ) > Date.now() ) await this.use( page , "docs.set" , { collection: name , id , fields: {} , delete_at } , act );
		const place = await Files.place( page , { collection: name , doc: id } , true );
		const there = ( await Files.listOf( page , { collection , id } , false ) ).items.map( ( file ) => file.id );
		const ids = new Map();
		for ( const file of files ) ids.set( file.id , await this.attach( page , place , file , new Set( there ) , act ) );
		if ( is_same ) return;
		// The doc may name its files.
		const text = JSON.stringify( data );
		const changed = [ ...ids ].reduce( ( text , [ old , id ] ) => old === id ? text : text.replaceAll( old , id ) , text );
		if ( changed !== text ) await this.put( page , name , id , Fields.read( changed ) , act );
		const wanted = new Set( ids.values() );
		for ( const file of there ) if ( !wanted.has( file ) ) await Files.ask( page , "files.delete" , { file } , undefined , act );
	},

	async put( page , name , id , data , act ) {
		// Only what the file says shares it, and not what new docs do here.
		const input = { collection: name , id , data , create: true , only_me: true };
		try {
			await this.use( page , "docs.replace" , input , act );
		} catch ( error ) {
			if ( error.code !== "id_taken" ) throw error;
			// It is in the trash.
			await this.use( page , "docs.restore" , { collection: name , id } , act );
			await this.use( page , "docs.replace" , input , act );
		}
	},

	// attach sends a file with the key that it had, and so with the same ID, and gives its ID.
	// If something else here has that ID, the next key follows from the one before.
	async attach( page , place , file , there , act ) {
		let key = file.key ?? Crypt.random( 32 );
		for ( let left = this.TRIES; ; left-- ) {
			const id = Crypt.fileId( key );
			if ( there.has( id ) ) return id;
			try {
				await Files.bring( page , place , await file.blob() , file.info , null , key , act );
				for ( const { key: own , copy , info , blob } of file.copies ?? [] ) {
					const of = { copy_of: id , copy };
					try {
						await Files.bring( page , place , await blob() , { ...info , ...of } , of , own , act );
					} catch ( error ) {
						// That one belongs to the other file.
						if ( error.code !== "id_taken" ) throw error;
						await Files.bring( page , place , await blob() , { ...info , ...of } , of , Crypt.random( 32 ) , act );
					}
				}
				return id;
			} catch ( error ) {
				if ( error.code !== "id_taken" || left === 0 ) throw error;
			}
			key = Crypt.subkey( key , "file.again" );
		}
	},
};
