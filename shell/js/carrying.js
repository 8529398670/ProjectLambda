// Docs that only a browser can open, on their way to another instance. The browser of whoever they
// belong to checks each one as it does when it opens them, seals its key for the new place and signs
// it there. What is in a doc stays as it is, so it does not go back to the host.
const Carrying = {
	// keepUp goes on with the moves of this person.
	async keepUp( page ) {
		// At an app's own address there are only the keys of that app.
		if ( Shell.main || !Owner.isOpen ) return;
		const { items } = await Transport.send( "carry.list" );
		for ( const { id , account , state } of items ) {
			if ( [ "switched" , "clearing" ].includes( state ) || !Owner.found?.accounts.some( ( one ) => one.id === account ) ) continue;
			// One that does not work keeps no other from it.
			await this.carry( page , id ).catch( ( error ) => console.error( error ) );
		}
	},

	// carry does all that waits in a move. Only one tab does it.
	carry( page , id ) {
		return navigator.locks.request( `lambda-carry ${id}` , { ifAvailable: true } , async ( lock ) => {
			if ( !lock ) return;
			const [ copies , failed , sent ] = [ new Map() , new Set() , new Set() ];
			for ( ;; ) {
				const due = await Transport.send( "carry.due" , { id , without: [ ...failed ] } );
				await this.sign( page , id , due );
				if ( due.items.length === 0 ) break;
				// The same state again would go on for ever.
				const stateOf = ( { uuid , revision } ) => `${uuid} ${revision}`;
				for ( const { doc } of due.items ) if ( sent.has( stateOf( doc ) ) ) failed.add( doc.uuid );
				due.items = due.items.filter( ( { doc } ) => !failed.has( doc.uuid ) );
				const docs = await this.seal( page , due , copies , failed );
				for ( const doc of docs ) sent.add( stateOf( doc ) );
				if ( docs.length > 0 ) await Transport.send( "carry.put" , { id , docs } );
			}
			// The rest waits, and the owner sees how many those are.
			if ( failed.size > 0 ) throw new Error( `${failed.size} docs cannot be carried.` );
		});
	},

	// sign makes the keys of the new account, and says as the old one where that goes.
	async sign( page , id , { from , account , went , needs_keys , needs_signature } ) {
		const input = {};
		if ( needs_keys ) input.keys = await Owner.account( account , Owner.version.list.key_number , Owner.secret );
		if ( needs_signature ) input.went = await this.signedWent( page , went , from.account , account );
		if ( Object.keys( input ).length === 0 ) return;
		await Transport.send( "carry.put" , { id , ...input } );
		if ( needs_keys ) await Owner.catchUp();
	},

	async signedWent( page , went , from , to ) {
		const owners = await Trust.ownerChain( ( Owner.found ?? await Owner.catchUp() ).owner_texts , await Trust.root( page.me.id ) );
		const { newest , all } = await Keys.of( from );
		const signed = [];
		for ( const { text , signatures } of went ) {
			const { kind , from: old , to: next } = JSON.parse( text );
			// Only the owner moves somebody, so the host cannot have them sign anything else.
			if ( kind !== "account" || next !== to || ![ from , to ].includes( old ) || !await Went.isByOwner( { text , signatures } , owners ) ) throw new CannotOpen();
			const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "merged.into" , [ text ] ) );
			signed.push( { text , signatures: [ { account: from , key_number: newest , signature } ] } );
		}
		if ( signed.length === 0 ) throw new CannotOpen();
		return signed;
	},

	// seal gives the docs of a batch for the new place. One that is not as it should be is left out.
	async seal( page , { instance , account , from , items , ...proofs } , copies , failed ) {
		const keys = await Keys.of( account );
		const docs = [];
		for ( const [ collection , some ] of Map.groupBy( items , ( { collection } ) => collection ) ) {
			if ( !copies.has( collection ) ) copies.set( collection , await this.open( page , from , collection ) );
			const copy = copies.get( collection );
			const take = ( some ) => copy.take( { ...proofs , items: some.map( ( { doc } ) => doc ) } , ++Copy.clock , false );
			// A single one that is wrong would keep all the others back.
			const isRight = await take( some ).then( () => true , () => false );
			for ( const one of some ) {
				try {
					if ( !isRight ) await take( [ one ] );
					docs.push( await this.sealOne( copy , new Copy( one.to , instance , account ) , keys , one ) );
				} catch ( error ) {
					console.error( error );
					failed.add( one.doc.uuid );
				}
			}
		}
		return docs;
	},

	// open gives the docs of the old place as this browser knows them, so that the host cannot have an
	// older state of one carried. Nothing of it is kept here again.
	async open( page , { instance , account } , collection ) {
		const copy = new Copy( collection , instance , account );
		copy.ask = ( verb , input ) => Docs.ask( page , verb , input );
		await copy.open();
		return copy;
	},

	async sealOne( copy , there , { newest , all } , { collection , to , id , doc: { uuid , revision } } ) {
		const item = copy.docs.get( uuid )?.item;
		// It did not take a state that somebody made who may not any more.
		if ( item?.revision !== revision || !item.sealed || item.list ) throw copy.bad( uuid );
		const key = copy.keyOf( item );
		const wrapped = Crypt.seal( Keys.forCollection( all.get( newest ) , to ) , "doc.key.account" , [ to , uuid , newest ] , key );
		Crypt.wipe( key );
		const { action , body , files_keys } = item.sealed;
		const next = { id , uuid , revision , deleted: item.deleted };
		const fields = there.fields( next , { action , key_number: newest , files_keys } , wrapped , Crypt.fromBase64( body ) );
		const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "doc.change" , fields ) );
		return { uuid , collection , revision , account: there.account , key_number: newest , key: Crypt.base64( wrapped ) , ...files_keys && { files_keys } , signature };
	},

	// follow has a change that waits go where its account is now. It gives the page to send it with, or
	// null if the account went nowhere.
	async follow( entry ) {
		const went = await Transport.send( "carry.went" , { account: entry.account } ).catch( ( error ) => {
			if ( error.code === "not_found" ) return null;
			throw error;
		});
		if ( !went ) return null;
		const page = await Page.openApart( entry.path , went.account );
		if ( page.address ) return null;
		const ids = new Map( went.renamed.map( ( { collection , was , now } ) => [ `${collection}/${was}` , now ] ) );
		const moved = ( one ) => {
			const of = went.collections[ one.of ] ?? one.of;
			const id = ids.get( `${of}/${one.id}` ) ?? one.id;
			return { ...one , of , id , ...one.input?.id === one.id && { input: { ...one.input , id } } };
		};
		const [ changes , questions ] = [ entry.changes.map( moved ) , entry.questions.map( moved ) ];
		Object.assign( entry , { account: went.account , instance: went.instance , path: page.start || "/" , key: went.collections[ entry.key ] ?? entry.key , changes , questions } );
		return page;
	},

	// start moves somebody to another instance, as the owner. `preview` is what they saw of it.
	async start( { account , to , role } , { into , preview } ) {
		const text = JSON.stringify( { kind: "account" , from: account , to: into , number: 1 , previous: null } );
		const { key } = await Owner.signer( Owner.secret );
		const signature = Crypt.base64( await Crypt.sign( key , "merged.into" , [ text ] ) );
		const went = [ { text , signatures: [ { key_number: Owner.version.list.key_number , signature } ] } ];
		return Transport.send( "carry.start" , { account , to , role , into , preview , went } );
	},
};
