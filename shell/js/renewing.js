// What an account signed counts for others only as long as it has no newer key, because a device that
// was removed still has the older ones. So the browser that removes one notes before that what counts,
// and signs it again after it: whom the account knows and its links. It does that by itself for what was
// done in this browser. The rest can be from the device that was removed, so it asks. The lists that the
// account manages get new secrets, which only the newest keys open.
const Renewing = {
	// before gives that by account. It runs while the keys of the owner are still opening, so it can use
	// nothing that waits for those. With `isSure` nobody is asked about any of it, because it was the same
	// human being who signed it.
	async before( accounts , isSure = false ) {
		const found = new Map();
		try {
			const { items } = await Transport.send( "signed.read" );
			for ( const { account , lists , links , known , is_behind: isBehind } of items ) {
				const keys = accounts.get( account );
				// What an account signed before it was merged into another one is signed again only then.
				if ( !keys || isBehind && !isSure ) continue;
				const some = { lists: [] , links: [] , known: [] , unsure: { links: [] , known: [] } };
				const counts = async ( label , fields , { signature , key_number: number } , isKept ) => {
					const key = keys.all.get( number );
					return Boolean( key ) && ( number === keys.newest || await isKept() ) && await Crypt.check( key.sign , label , fields , Crypt.fromBase64( signature ) );
				};
				for ( const one of lists ) {
					const [ { id , number } , hash ] = [ JSON.parse( one.text ) , Crypt.hashText( one.text ) ];
					const isKept = async () => {
						const kept = await Store.kept( "lists" , id );
						return kept?.hash === hash && ( kept.sure ?? kept.number ) >= number;
					};
					if ( id === one.id && await counts( "list.text" , [ one.text ] , one , isKept ) ) some.lists.push( { id , number , hash } );
				}
				for ( const { id , text , ...one } of links ) {
					if ( JSON.parse( text ).id === id && await counts( "link.text" , [ text ] , one , () => Links.isKept( id , text ) ) ) ( isSure || await Links.isOwn( id , text ) ? some : some.unsure ).links.push( { id , text } );
				}
				for ( const { person , name , hash , number , signature } of known ) {
					const isKept = async () => {
						const kept = await Store.kept( "people" , person );
						return kept?.first === hash && !kept.isUnchecked;
					};
					if ( await counts( "person.known" , [ person , Crypt.fromBase64( hash ) ] , { signature , key_number: number } , isKept ) ) ( isSure || await Firsts.of( "own_known" , `${account} ${person}` ) === hash ? some : some.unsure ).known.push( { person , name , hash } );
				}
				found.set( account , some );
			}
		} catch ( error ) { console.error( error ); }
		return found;
	},

	// join puts what other accounts signed to that. Where one of them has another one that stands for it,
	// that one knows the same people from then on.
	join( found , more , into ) {
		const all = new Map( found );
		for ( const [ account , some ] of more ) {
			const to = into.get( account );
			if ( !to ) { all.set( account , some ); continue; }
			const own = all.get( to ) ?? { lists: [] , links: [] , known: [] , unsure: { links: [] , known: [] } };
			const isNew = ( { person } ) => !own.known.some( ( one ) => one.person === person );
			all.set( to , { ...own , known: [ ...own.known , ...some.known.filter( isNew ) ] } );
		}
		return all;
	},

	// renewed notes it once there are new keys, and does the rest while the person goes on. If that does
	// not get done now, a later page of this browser does it.
	async renewed( found ) {
		Trust.accounts.clear();
		for ( const [ account , { lists , links , known , unsure } ] of found ) {
			for ( const { id , number , hash } of lists ) {
				const kept = await Store.kept( "lists" , id );
				if ( !kept || kept.number < number || kept.number === number && kept.hash === hash ) await Store.keep( "lists" , id , { number , hash , sure: number } );
			}
			for ( const { id , text } of links ) await Links.keep( id , text );
			// They count again only after a yes, also in this browser.
			for ( const { id } of unsure.links ) await Links.unkeep( id );
			const before = await Firsts.of( "unsure" , account ) ?? { links: [] , known: [] };
			const isOther = ( name , of ) => ( one ) => !of[ name ].some( ( other ) => other[ name === "links" ? "id" : "person" ] === one[ name === "links" ? "id" : "person" ] );
			const all = { links: [ ...before.links.filter( isOther( "links" , unsure ) ) , ...unsure.links ] , known: [ ...before.known.filter( isOther( "known" , unsure ) ) , ...unsure.known ] };
			await Firsts.keep( "unsure" , account , all.links.length + all.known.length > 0 ? all : null );
			await Firsts.keep( "signed" , account , { links , known } );
		}
		( async () => {
			for ( const account of found.keys() ) {
				try {
					await this.finish( account );
					await this.renewLists( account );
					await this.askAbout( account );
				} catch ( error ) { console.error( error ); }
			}
		})();
	},

	// finish signs again what was noted for an account.
	finish( account ) {
		if ( Shell.main ) return;
		return navigator.locks.request( `lambda-signed ${account}` , async () => {
			const noted = await Firsts.of( "signed" , account );
			if ( !noted ) return;
			await this.sign( account , noted );
			await Firsts.keep( "signed" , account , null );
		});
	},

	async sign( account , { links , known } ) {
		// What is gone since then needs nothing.
		const go = ( work ) => work().catch( ( error ) => { if ( ![ "not_found" , "changed" ].includes( error.code ) ) throw error; } );
		for ( const { person , hash } of known ) await go( () => Letting.trust( person , account , hash ) );
		for ( const { id , text } of links ) await go( async () => {
			const { newest , all } = await Keys.of( account );
			const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "link.text" , [ text ] ) );
			await Transport.send( "signed.link" , { account , id , signature , key_number: newest } );
			await Links.keep( id , text );
			await Firsts.keep( "own_links" , id , Crypt.hashText( text ) );
		});
	},

	// askAbout asks about what was not done in this browser, until there is an answer. After a no the links
	// end, and nobody gets anything any more only because the account vouched for them.
	askAbout( account ) {
		if ( Shell.main ) return;
		return navigator.locks.request( `lambda-unsure ${account}` , async () => {
			const unsure = await Firsts.of( "unsure" , account );
			if ( !unsure ) return;
			const { links , known } = unsure;
			const lines = [ Text.get( "devices.unsure" ) , known.length > 0 && Text.get( "devices.unsure_known" , { names: Sharing.join( known.map( ( { name } ) => name ?? Text.get( "sharing.somebody" ) ) ) } ) , links.length > 0 && Text.get( "devices.unsure_links" , { count: links.length } ) , Text.get( "devices.unsure_ask" ) ];
			const isYes = await Ask.show( Text.get( "devices.unsure_heading" ) , lines.filter( Boolean ).join( " " ) , Text.get( "devices.unsure_yes" ) , Text.get( "devices.unsure_no" ) );
			if ( isYes === null ) return;
			const left = [];
			if ( isYes ) {
				await this.sign( account , unsure );
				Trust.accounts.clear();
			} else {
				for ( const { person } of known ) await Trust.doubt( person );
				Trust.accounts.clear();
				const page = links.length > 0 && await Page.openAccount( account );
				for ( const link of links ) {
					try {
						await Links.stop( page , { id: link.id } );
					} catch ( error ) {
						// Somebody can have ended it since. If the host only says so, this browser gives it nothing
						// more all the same.
						if ( error.code === "not_found" ) continue;
						console.error( error );
						left.push( link );
					}
				}
			}
			// It asks again about those that did not end.
			await Firsts.keep( "unsure" , account , left.length > 0 ? { links: left , known: [] } : null );
			if ( left.length > 0 ) await Ask.show( Text.get( "devices.unsure_heading" ) , Text.get( "devices.unsure_left" , { count: left.length } ) , Text.get( "ask.ok" ) , "" );
		});
	},

	// renewLists gives the lists new secrets that need them. It asks nothing, because the person did not
	// open the page of an app for that.
	async renewLists( account ) {
		const page = await Page.openAccount( account );
		const context = await Sharing.open( page );
		const { items } = await context.ask( "lists.due" , {} );
		for ( const item of items ) await Sharing.renew( page , context , item , true ).catch( ( error ) => console.error( error ) );
		// The open page can have made a new secret while a link was not signed again yet.
		const { links } = await context.ask( "lists.due" , {} );
		if ( links.length > 0 ) await Links.keepUp( context , links );
	},
};
