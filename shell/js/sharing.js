// Who has a doc besides its owner, and the groups. Every change of that is made and signed here,
// and the host only keeps it. A page can ask for one, and the person is asked before it gives a
// doc to somebody whom it gave none before.
const Sharing = {
	// How many lists a doc can have after each other before somebody has to look.
	TRIES: 10,
	// How often a tab looks what it can do for the lists that its account manages, and how long
	// after a page has opened it begins, in milliseconds.
	EVERY: 10 * 60 * 1000,
	AFTER: 3000,

	DOCS: { "docs.access": "access" , "docs.share": "share" , "docs.leave": "leave" , "docs.give": "give" , "docs.put_in_group": "putInGroup" },
	// How many docs go under a group in one request.
	AT_ONCE: 50,
	OTHERS: { "groups.create": "makeGroup" , "groups.list": "groups" , "groups.members": "groupMembers" , "groups.change": "changeGroup" , "groups.leave": "leaveGroup" , "groups.rename": "renameGroup" , "groups.delete": "deleteGroup" , "people.find": "find" , "page.share": "openPanel" , "page.groups": "openGroups" },

	timer: 0,
	// Whom the person did not want to check, for what browsers do by themselves.
	declined: new Set(),

	// open gives the lists of the account with which a page is open, and how the host is asked.
	async open( page ) {
		const lists = Shared.of( page.me.id , await Keys.of( page.me.id ) );
		return { lists , me: page.me.id , ask: ( verb , input , act ) => Docs.ask( page , verb , input , act ) };
	},

	// ofDoc runs a verb about who has a doc.
	async ofDoc( page , verb , input , act ) {
		const collection = Docs.collection( page , input , verb !== "docs.access" );
		if ( verb === "docs.put_in_group" ) return this.putInGroup( page , collection , input , act );
		const id = Docs.checkId( Docs.text( input , "id" ) , "id" );
		return this[ this.DOCS[ verb ] ]( page , collection , id , input , act );
	},

	// answer gives the envelope for the other verbs of a page.
	async answer( page , { verb , input } , act ) {
		try {
			return { status: 200 , request_id: Transport.newId() , result: await this[ this.OTHERS[ verb ] ]( page , Fields.isObject( input ) ? input : {} , false , act ) };
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	refuse( code , message , status = 403 ) {
		return Docs.failure( status , code , message );
	},

	// Members.

	// read takes what a page says of people and groups. Whoever `can` be null is off the list.
	read( input , field ) {
		const seen = new Set();
		return Fields.list( input , field ).map( ( one ) => {
			const wrong = ( message ) => Fields.wrong( field , message );
			if ( !Fields.isObject( one ) ) throw wrong( `${field} must be a list of objects.` );
			const { account , group , can = "read" , manages = false } = one;
			const until = one.until ?? undefined;
			if ( ( account === undefined ) === ( group === undefined ) || !ListText.isId( account ?? group ) ) throw wrong( "Each one has either account or group, a UUID." );
			if ( can !== null && !ListText.RIGHTS.includes( can ) ) throw wrong( "can must be read, add or change, or null to take somebody off." );
			if ( typeof manages !== "boolean" || manages && ( group || until || can !== "change" ) ) throw wrong( "Only a person who can change everything can manage who has it." );
			const ends = until === undefined ? undefined : Docs.time( until );
			const who = ListText.whoOf( one );
			if ( seen.has( who ) ) throw wrong( "Somebody is there twice." );
			seen.add( who );
			return { ...account ? { account } : { group } , can , ...manages && { manages } , ...ends && { until: ends } };
		});
	},

	// apply gives the members after a change.
	apply( members , changes ) {
		const all = new Map( members.map( ( member ) => [ ListText.whoOf( member ) , member ] ) );
		for ( const change of changes ) {
			if ( change.can === null ) all.delete( ListText.whoOf( change ) );
			else all.set( ListText.whoOf( change ) , change );
		}
		return [ ...all.values() ];
	},

	manager( account ) {
		return { account , can: "change" , manages: true };
	},

	// accountsOf gives everybody whom members lead to.
	accountsOf( lists , members ) {
		return [ ...new Set( members.flatMap( ( { account , group } ) => account ? [ account ] : ( lists.newest( group )?.members ?? [] ).map( ( one ) => one.account ) ) ) ];
	},

	// loadGroups gets the groups that members name, also those that this account is not on a list
	// with yet.
	async loadGroups( { lists , ask } , members , isFresh = false ) {
		const groups = members.filter( ( { group } ) => group ).map( ( { group } ) => ( { id: group , number: 0 } ) );
		if ( groups.length > 0 ) await lists.load( ask , groups , isFresh );
		if ( groups.some( ( { id } ) => !lists.newest( id ) ) ) throw this.refuse( "bad_list" , "You are in no such group." , 400 );
	},

	// names gives what people and groups are called, by their UUIDs.
	async names( { ask } , ids ) {
		const found = new Map();
		for ( let at = 0; at < ids.length; at += SharedLists.MOST ) {
			const { items } = await ask( "people.find" , { ids: ids.slice( at , at + SharedLists.MOST ) } );
			for ( const item of items ) found.set( item.id , item );
		}
		return found;
	},

	nameOf( found , id ) {
		const one = found.get( id );
		return one?.is_everyone ? Text.get( "sharing.everyone" ) : one?.name ?? Text.get( "sharing.somebody" );
	},

	join( names ) {
		return new Intl.ListFormat( [] , { type: "conjunction" } ).format( names );
	},

	// check asks the person when nobody has checked yet that somebody is who the host says. A yes
	// counts from then on.
	async check( page , { ask , me , lists } , members ) {
		const groups = members.filter( ( { group } ) => group ).map( ( { group } ) => group );
		for ( const id of groups ) if ( !lists.newest( id ) || lists.isHosts( id ) ) throw lists.bad( id );
		return this.checkAccounts( page , { ask , me } , [ ...this.accountsOf( lists , members ) , ...groups.map( ( id ) => lists.secretBy( id ) ) ] );
	},

	async checkAccounts( page , { ask , me } , accounts ) {
		const known = await Trust.of( me , ask , [ ...new Set( accounts ) ] );
		const isNew = [ ...known ].filter( ( [ , { state } ] ) => state === "new" );
		if ( isNew.length === 0 ) return;
		const names = await this.names( { ask } , isNew.map( ( [ id ] ) => id ) );
		const text = Text.get( "sharing.unchecked" , { names: this.join( isNew.map( ( [ id ] ) => this.nameOf( names , id ) ) ) } );
		const isYes = await Ask.show( Text.get( "sharing.unchecked_heading" ) , text , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo();
		for ( const [ , one ] of isNew ) Trust.accept( one );
	},

	// askShut asks before the host cannot open docs any more that it can open until now.
	async askShut( page ) {
		const isYes = await Ask.show( Text.get( "sharing.shut_heading" ) , Text.get( "sharing.shut" ) , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo();
	},

	// save saves a list, and asks when its secret would go to somebody whom nobody has checked.
	// With `isQuiet`, which is for what the person did not start, a no holds until the page is
	// loaded again.
	async save( page , context , what , change , { isQuiet = false , ...more } = {} ) {
		const isShut = await Picks.shuts( page , context , what.id , change );
		if ( isShut && !isQuiet ) await this.askShut( page );
		for ( ; ; ) {
			const before = context.lists.newest( what.id )?.secret.number;
			try {
				const saved = await context.lists.save( context.ask , what , change , { ...more , isShut } );
				// Whoever left has no list any more.
				if ( before && saved?.secret.number > before ) await Links.follow( context , what.id );
				return saved;
			} catch ( error ) {
				if ( error.code !== "unchecked" ) throw error;
				const { accounts } = error.details;
				if ( isQuiet && accounts.some( ( id ) => this.declined.has( id ) ) ) throw error;
				try {
					await this.checkAccounts( page , context , accounts );
				} catch ( no ) {
					if ( isQuiet && no.isAnswer ) for ( const id of accounts ) this.declined.add( id );
					throw no;
				}
			}
		}
	},

	// allow asks once for each app and person or group before a page gives something to them, and
	// once more before it lets them manage it.
	async allow( page , context , before , after ) {
		const { me } = context;
		const had = new Map( before.map( ( member ) => [ ListText.whoOf( member ) , member ] ) );
		const added = after.filter( ( member ) => {
			const old = had.get( ListText.whoOf( member ) );
			return member.account !== me && ( !old || member.manages && !old.manages );
		});
		const place = ( { account , group , manages } ) => `${account ?? group}${manages ? " manages" : ""}`;
		const asked = await this.notGiven( page , me , added , place );
		if ( asked.length === 0 ) return;
		const names = await this.names( context , asked.map( ( { account , group } ) => account ?? group ) );
		const said = ( some ) => this.join( some.map( ( { account , group } ) => this.nameOf( names , account ?? group ) ) );
		const managers = asked.filter( ( { manages } ) => manages );
		const lines = [ Text.get( "sharing.ask" , { app: page.app.name , names: said( asked ) } ) , managers.length > 0 && Text.get( "sharing.ask_manages" , { names: said( managers ) } ) ];
		await this.ask( page , "sharing.ask_heading" , lines.filter( Boolean ).join( " " ) , "sharing.share" );
		for ( const member of asked ) this.giveTo( page , me , place( member ) );
	},

	async ask( page , heading , text , yes ) {
		const isYes = await Ask.show( Text.get( heading ) , text , Text.get( yes ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo();
	},

	// saidNo is for a question that is not asked again when something is tried once more.
	saidNo() {
		return Object.assign( this.refuse( "not_allowed" , "The person did not want that." ) , { isAnswer: true } );
	},

	// notGiven gives those for which this person has not said yes to an app yet.
	async notGiven( page , me , all , place ) {
		page.given ??= new Set();
		const kept = await Promise.all( all.map( async ( one ) => page.given.has( place( one ) ) || Boolean( await Store.kept( "given" , `${page.app.id} ${me} ${place( one )}` ) ) ) );
		return all.filter( ( _ , at ) => !kept[ at ] );
	},

	giveTo( page , me , place ) {
		( page.given ??= new Set() ).add( place );
		Store.keep( "given" , `${page.app.id} ${me} ${place}` , true );
	},

	// mayChange asks once before an app changes a group that it did not make.
	async mayChange( page , context , id ) {
		const place = ( group ) => `${group} changes`;
		if ( ( await this.notGiven( page , context.me , [ id ] , place ) ).length === 0 ) return;
		const names = await this.names( context , [ id ] );
		await this.ask( page , "sharing.ask_group_heading" , Text.get( "sharing.ask_group" , { app: page.app.name , group: this.nameOf( names , id ) } ) , "sharing.ask_group_yes" );
		this.giveTo( page , context.me , place( id ) );
	},

	// show gives members as a page and the panel see them.
	async show( context , members , isSealed ) {
		const { ask , me , lists } = context;
		const names = await this.names( context , members.map( ( { account , group } ) => account ?? group ) );
		const accounts = members.filter( ( { account } ) => account ).map( ( { account } ) => account );
		const known = isSealed ? await Trust.of( me , ask , accounts ) : new Map();
		return members.map( ( { account , group , can , manages = false , until } ) => {
			const id = account ?? group;
			const state = known.get( id )?.state;
			return {
				...account ? { account } : { group , is_everyone: names.get( id )?.is_everyone === true , count: lists.newest( group )?.members.length ?? 0 },
				name: this.nameOf( names , id ) , can , manages , until: until ?? null,
				is_waiting: state === "none" , is_unchecked: state === "new" || state === "changed" , is_gone: names.get( id )?.is_gone === true,
			};
		});
	},

	// Docs.

	// itemOf gives a doc as the host has it now, whoever can open it.
	async itemOf( page , collection , id ) {
		if ( await Docs.isPlain( page , collection ) ) {
			const item = await Docs.ask( page , "docs.get" , { collection: collection.name , id } );
			if ( !item.sealed ) return item;
			Docs.copy( page , collection ).hasSealed = true;
		}
		await Docs.fetch( page , collection , [ id ] );
		const doc = Docs.copy( page , collection ).find( id );
		if ( !doc ) throw Docs.noDoc();
		return doc.item;
	},

	// membersOf gives who has a doc, as a list would say it.
	async membersOf( { lists , ask } , item ) {
		if ( !item.list ) return [ this.manager( item.owner ) ];
		await lists.load( ask , [ { id: item.list.id } ] , true );
		const list = lists.newest( item.list.id );
		if ( !list ) throw Docs.noDoc();
		return list.kind === "group" ? [ { group: list.id , can: "change" } ] : list.members;
	},

	rightsOf( { lists , me } , item ) {
		const own = item.list ? lists.rights( item.list.id ) : { can: "change" , manages: true };
		if ( !own ) throw Docs.noDoc();
		return { can: own.can , manages: own.manages || own.can === "change" && item.owner === me };
	},

	async access( page , collection , id ) {
		const context = await this.open( page );
		const item = await this.itemOf( page , collection , id );
		const members = await this.membersOf( context , item );
		const { owner } = item;
		const names = await this.names( context , [ owner ] );
		return { owner: { account: owner , name: this.nameOf( names , owner ) } , ...this.rightsOf( context , item ) , members: await this.show( context , members , Boolean( item.sealed ) ) };
	},

	// share adds and changes who has a doc, and takes off whoever `can` is null for.
	async share( page , collection , id , input , act ) {
		const context = await this.open( page );
		const changes = this.read( input , "with" );
		if ( changes.some( ( { account , can } ) => account === context.me && can !== "change" ) ) throw this.refuse( "bad_input" , "Use docs.leave to leave a doc." , 400 );
		return this.change( page , context , collection , id , changes , act );
	},

	// stepOf is for one request of several that are one action.
	stepOf( act = {} ) {
		return { ...act , action_id: Transport.newId() , ...act.action_id && { part_of: act.part_of ?? act.action_id } };
	},

	// note remembers that something was shared, which can be taken back.
	note( page , { part_of , action_id } = {} ) {
		if ( page.done && action_id ) Undo.note( page , part_of ?? action_id );
	},

	// change does it. `isGiving` is for a doc that gets another owner, which nobody takes back.
	async change( page , context , collection , id , changes , act , isAsked = false , isGiving = false ) {
		const { me , lists } = context;
		const item = await this.itemOf( page , collection , id );
		const before = await this.membersOf( context , item );
		if ( !this.rightsOf( context , item ).manages ) throw this.refuse( "not_allowed" , "Only somebody who manages the doc can share it." );
		const added = changes.filter( ( { can } ) => can !== null );
		await this.loadGroups( context , added );
		// Whoever makes the list manages it.
		const after = this.apply( this.apply( before , [ this.manager( me ) ] ) , changes );
		if ( !isAsked ) await this.allow( page , context , before , after );
		if ( item.sealed ) await this.check( page , context , added );
		if ( item.sealed && !item.list && await Picks.closes( page , context , before , after ) ) await this.askShut( page );
		const share = !isGiving && { share: { collection: collection.name , doc: item.uuid } , act: this.stepOf( act ) };
		const list = await this.saveOwn( page , context , collection , item , ( now ) => this.apply( now , changes ) , after , share || {} );
		if ( item.list?.id !== list ) await this.move( page , collection , item , list , act );
		if ( share ) this.note( page , act );
		return { members: await this.show( context , lists.newest( list ).members , Boolean( item.sealed ) ) };
	},

	// saveOwn saves the list that is for one doc alone, and gives its UUID. That follows from the
	// doc, so that a second try finds what the first one made. The doc can have been under another
	// one before, which somebody else managed. `more` goes to the save of the list.
	async saveOwn( page , context , collection , item , change , all , { isOpen = !item.sealed , ...more } = {} ) {
		const { lists , ask , me } = context;
		for ( let at = 0; at < this.TRIES; at++ ) {
			const id = Crypt.listFor( "list.doc" , [ collection.id , item.uuid ] , String( at ) );
			const isCurrent = item.list?.id === id;
			await lists.load( ask , [ { id } ] , true );
			const known = lists.newest( id );
			// Whoever made its secret knows it, also when they are not on it any more.
			if ( known && ( !ListText.isManagedBy( known , me ) || !isCurrent && lists.secretBy( id ) !== me ) ) continue;
			try {
				await this.save( page , context , { id , kind: "list" } , ( now ) => isCurrent ? change( now ) : all , { isOpen , ...more } );
				return id;
			} catch ( error ) {
				if ( error.code !== "changed" || lists.newest( id ) ) throw error;
			}
		}
		// Somebody else has all of them. A second try then leaves a list that nothing is under.
		const id = Transport.newId();
		await this.save( page , context , { id , kind: "list" } , () => all , { isOpen , ...more } );
		return id;
	},

	// takeBack takes back what an action gave of a doc or a group. Whoever had less before that has
	// it again, and whoever got less since then keeps that.
	async takeBack( page , { collection: name , id , uuid , group , gave } , act ) {
		const context = await this.open( page );
		const back = ( keeps ) => ( now ) => now.flatMap( ( member ) => {
			const one = gave.find( ( one ) => ListText.whoOf( one ) === ListText.whoOf( member ) );
			if ( !one || member.account && member.account === keeps ) return [ member ];
			return one.before ? [ this.least( member , one.before ) ] : [];
		});
		const isSame = ( now , change ) => {
			const after = change( now );
			return after.length === now.length && after.every( ( member , at ) => ListText.isSameMember( member , now[ at ] ) );
		};
		if ( group ) {
			const { members } = await this.group( context , group );
			const change = back( context.me );
			if ( !isSame( members , change ) ) await this.save( page , context , { id: group } , change );
			return null;
		}
		const collection = Docs.collection( page , { collection: name } , true );
		let item = null;
		try { item = await this.itemOf( page , collection , id ); } catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
		}
		// With the doc itself gone, nobody has anything of it.
		if ( item?.uuid !== uuid || !item.list ) return null;
		const change = back( item.owner );
		const members = await this.membersOf( context , item );
		if ( isSame( members , change ) ) return null;
		const list = await this.saveOwn( page , context , collection , item , change , this.apply( change( members ) , [ this.manager( context.me ) ] ) );
		if ( list !== item.list.id ) await this.move( page , collection , item , list , act );
		return { collection: collection.name , id: item.id , uuid , deleted: false };
	},

	least( { can , manages = false , until , ...who } , before ) {
		const ends = [ until , before.until ].filter( Boolean ).sort( ( one , other ) => Date.parse( one ) - Date.parse( other ) );
		const right = ListText.RIGHTS[ Math.min( ListText.RIGHTS.indexOf( can ) , ListText.RIGHTS.indexOf( before.can ) ) ];
		return { ...who , can: right , ...manages && before.manages && { manages: true } , ...ends.length > 0 && { until: ends[ 0 ] } };
	},

	// move puts a doc under a list, or under a group.
	async move( page , collection , item , list , act = {} ) {
		const step = this.stepOf( act );
		if ( !item.sealed ) return Docs.ask( page , "docs.move" , { collection: collection.name , id: item.id , list } , step );
		const change = this.moving( collection , item , list );
		const [ done ] = await Docs.inTurn( [ change ] , () => Docs.write( page , [ change ] , step ) );
		return done;
	},

	// putInGroup puts docs under a group, as if they had been made there. Whoever had one in another
	// way has it no more. Those that are there already stay as they are, so it can be asked again.
	async putInGroup( page , collection , input , act ) {
		const context = await this.open( page );
		const group = Docs.text( input , "group" );
		if ( !ListText.isId( group ) ) throw Fields.wrong( "group" , "group must be a UUID." );
		const ids = [ ...new Set( Fields.list( input , "ids" ).map( ( id ) => Docs.checkId( id , "ids" ) ) ) ];
		if ( ids.length > Docs.MOST ) throw Fields.wrong( "ids" , `ids can have ${Docs.MOST} at most.` );
		await this.loadGroups( context , [ { group } ] , true );
		if ( context.lists.newest( group ).kind !== "group" ) throw this.refuse( "bad_list" , "You are in no such group." , 400 );
		if ( ( context.lists.rights( group )?.can ?? "read" ) === "read" ) throw this.refuse( "read_only" , "You can only read in this group." );
		await this.allow( page , context , [] , [ { group } ] );
		const items = ( await this.itemsOf( page , collection , ids ) ).filter( ( { list } ) => list?.id !== group );
		await context.lists.load( context.ask , items.filter( ( { list } ) => list ).map( ( { list } ) => ( { id: list.id , number: list.number } ) ) );
		if ( items.some( ( item ) => !this.rightsOf( context , item ).manages ) ) throw this.refuse( "not_allowed" , "Only somebody who manages a doc can put it in a group." );
		const sealed = items.filter( ( item ) => item.sealed );
		if ( sealed.length > 0 ) await this.check( page , context , [ { group } ] );
		for ( let at = 0; at < sealed.length; at += this.AT_ONCE ) {
			const changes = sealed.slice( at , at + this.AT_ONCE ).map( ( item ) => this.moving( collection , item , group ) );
			await Docs.inTurn( changes , () => Docs.write( page , changes , this.stepOf( act ) ) );
		}
		for ( const item of items.filter( ( item ) => !item.sealed ) ) await this.move( page , collection , item , group , act );
		return { moved: items.length };
	},

	// itemsOf gives docs as the host has them now, and throws if one is not there.
	async itemsOf( page , collection , ids ) {
		if ( ids.length === 0 ) return [];
		if ( await Docs.isPlain( page , collection ) ) {
			const { items , missing } = await Docs.ask( page , "docs.get" , { collection: collection.name , ids } );
			if ( missing.length > 0 ) throw Docs.noDoc();
			if ( !items.some( ( item ) => item.sealed ) ) return items;
			Docs.copy( page , collection ).hasSealed = true;
		}
		await Docs.fetch( page , collection , ids );
		const copy = Docs.copy( page , collection );
		return ids.map( ( id ) => {
			const doc = copy.find( id );
			if ( !doc ) throw Docs.noDoc();
			return doc.item;
		});
	},

	moving( collection , item , list ) {
		return { verb: "docs.move" , input: {} , collection , isNew: false , id: item.id , base: null , create: false , to: list };
	},

	async leave( page , collection , id ) {
		const context = await this.open( page );
		const { lists , me } = context;
		const item = await this.itemOf( page , collection , id );
		const members = await this.membersOf( context , item );
		if ( item.owner === me ) throw this.refuse( "bad_list" , "Give the doc to somebody else first." , 400 );
		if ( lists.newest( item.list.id ).kind === "group" || !members.some( ( { account } ) => account === me ) ) throw this.refuse( "bad_list" , "You have this doc through a group." , 400 );
		await this.save( page , context , { id: item.list.id } , ( now ) => now.filter( ( { account } ) => account !== me ) , { isOpen: !item.sealed } );
		Docs.copy( page , collection ).loseList( item.list.id );
		return {};
	},

	// give makes somebody else the owner of a doc. Without `keep`, whoever gives it away does not
	// have it any more.
	async give( page , collection , id , input , act , isAsked = false ) {
		const context = await this.open( page );
		const account = Docs.text( input , "account" );
		const { keep = false } = input;
		if ( !ListText.isId( account ) ) throw Fields.wrong( "account" , "account must be a UUID." );
		if ( typeof keep !== "boolean" ) throw Fields.wrong( "keep" , "keep must be true or false." );
		if ( !isAsked ) {
			const names = await this.names( context , [ account ] );
			await this.ask( page , "sharing.ask_give_heading" , Text.get( keep ? "sharing.ask_give" : "sharing.ask_give_all" , { app: page.app.name , name: this.nameOf( names , account ) } ) , "sharing.give" );
		}
		await this.change( page , context , collection , id , [ this.manager( account ) ] , act , true , true );
		await context.ask( "docs.give" , { collection: collection.name , id , account } , act );
		if ( !keep && account !== context.me ) await this.leave( page , collection , id );
		return {};
	},

	// mayPlace asks before new docs go to a group that a page names. What a collection says is up
	// to whoever set it up.
	async mayPlace( page , changes ) {
		const named = [ ...new Set( changes.map( ( { input } ) => input.group ).filter( ( group ) => typeof group === "string" ) ) ];
		if ( named.length === 0 ) return;
		const context = await this.open( page );
		const ids = await Promise.all( named.map( ( group ) => this.groupNamed( context , group ) ) );
		await this.allow( page , context , [] , [ ...new Set( ids ) ].filter( Boolean ).map( ( group ) => ( { group } ) ) );
	},

	// placeFor gives the list that a new doc goes under, which only this account opens without one.
	async placeFor( page , collection , { group = null , others_can = null , only_me = null } ) {
		if ( ![ true , false , null ].includes( only_me ) || only_me && ( group ?? others_can ) !== null ) throw Fields.wrong( "only_me" , "only_me must be true or false, and not go with a group." );
		if ( only_me ) return undefined;
		if ( group !== null && typeof group !== "string" ) throw Fields.wrong( "group" , "group must be a text." );
		if ( others_can !== null && !ListText.RIGHTS.includes( others_can ) ) throw Fields.wrong( "others_can" , "others_can must be read, add or change." );
		const kind = group === null ? collection.seen_by ?? "maker" : "group";
		if ( kind === "maker" ) return undefined;
		const context = await this.open( page );
		const { lists , ask , me } = context;
		const needsGroup = ( message ) => this.refuse( "needs_group" , message , 400 );
		const isEveryone = kind === "everyone";
		const can = others_can ?? collection.others_can ?? ( isEveryone ? "read" : null );
		const named = group ?? collection.group ?? null;
		if ( !isEveryone && named === null ) throw needsGroup( "Say which group the doc is for." );
		const id = isEveryone ? Crypt.listFor( "list.everyone" , [ page.instance.id ] ) : await this.groupNamed( context , named , group === null );
		if ( id ) await lists.load( ask , [ { id , number: 0 } ] );
		if ( !id || !lists.newest( id ) ) throw needsGroup( isEveryone ? "An admin has to open the app once before others can use it." : "You are in no group with that name." );
		if ( !isEveryone && ( lists.rights( id )?.can ?? "read" ) === "read" ) throw this.refuse( "read_only" , "You can only read in this group." );
		await this.check( page , context , [ { group: id } ] );
		return can === null ? id : this.listOf( page , context , collection , id , can );
	},

	// listOf gives the list with which this account gives a group a right to its own docs. It is
	// the same one for all of a collection. Its UUID follows from a secret, so that nobody else can
	// make one there first.
	async listOf( page , context , collection , group , can ) {
		const { lists , ask , me } = context;
		const own = Crypt.subkey( lists.keys.all.get( lists.keys.newest ).own , "account.lists" );
		const list = Crypt.listFor( "list.shared" , [ me , collection.id , group ] , `${can} ${Crypt.base64( own )}` );
		const members = [ this.manager( me ) , { group , can } ];
		await lists.load( ask , [ { id: list , number: 0 } ] );
		const known = lists.newest( list );
		if ( !known ) await this.save( page , context , { id: list , kind: "list" } , () => members );
		else if ( lists.secretBy( list ) !== me || known.members.length !== 2 || !members.every( ( member ) => known.members.some( ( one ) => ListText.isSameMember( one , member ) ) ) ) throw lists.bad( list );
		return list;
	},

	async groupNamed( { ask } , name , isSetting = false ) {
		if ( ListText.isId( name ) ) return name;
		const { items } = await ask( "groups.list" , {} );
		// Anybody can give a group any name, so only some count, and two with the same one do not.
		const named = items.filter( ( one ) => one.name === name && ( one.is_admins || !isSetting && one.is_own_name ) );
		return named.length === 1 ? named[ 0 ].id : null;
	},

	// Groups.

	async find( page , input ) {
		const { items } = await Docs.ask( page , "people.find" , input );
		return { items: items.map( ( one ) => one.is_everyone ? { ...one , name: Text.get( "sharing.everyone" ) } : one ) };
	},

	async groups( page , input = {} ) {
		const { items } = await Docs.ask( page , "groups.list" , input );
		return { items: items.map( ( one ) => one.is_everyone ? { ...one , name: Text.get( "sharing.everyone" ) } : one ) };
	},

	idOf( input ) {
		const id = Docs.text( input , "id" );
		if ( !ListText.isId( id ) ) throw Fields.wrong( "id" , "id must be a UUID." );
		return id;
	},

	async makeGroup( page , input , isAsked = false , act = { action_id: Transport.newId() } ) {
		const context = await this.open( page );
		const name = Docs.text( input , "name" ).trim();
		if ( name === "" || [ ...name ].length > 100 ) throw Fields.wrong( "name" , "A group has a name of 1 to 100 letters." );
		const own = [ this.manager( context.me ) ];
		const members = this.apply( this.readForGroup( input ) , own );
		if ( !isAsked ) await this.allow( page , context , own , members );
		await this.check( page , context , members );
		const id = Transport.newId();
		await this.save( page , context , { id , kind: "group" , name } , () => members , { share: {} , act: this.stepOf( act ) } );
		if ( members.length > 1 ) this.note( page , act );
		// An app may go on with a group that it made.
		if ( !isAsked ) for ( const place of [ id , `${id} changes` ] ) this.giveTo( page , context.me , place );
		return { id , name };
	},

	readForGroup( input ) {
		const members = this.read( input , "members" );
		if ( members.some( ( { group } ) => group ) ) throw Fields.wrong( "members" , "A group has only people in it." );
		return members;
	},

	// group gets one as it is now.
	async group( context , id ) {
		await context.lists.load( context.ask , [ { id } ] , true );
		const group = context.lists.newest( id );
		if ( group?.kind !== "group" ) throw this.refuse( "not_found" , "There is no such group." , 404 );
		return group;
	},

	async groupMembers( page , input ) {
		const context = await this.open( page );
		const { members } = await this.group( context , this.idOf( input ) );
		return { items: await this.show( context , members , true ) };
	},

	// keysOf gives who has an API key that opens the docs of a group, and whether any can.
	async keysOf( page , id ) {
		const context = await this.open( page );
		await this.group( context , id );
		const { no_keys: isShut , opened_by_keys: accounts } = context.lists.lists.get( id ).said;
		return { isShut , names: accounts.length > 0 ? [ ...( await this.names( context , accounts ) ).values() ].map( ( { name } ) => name ) : [] };
	},

	// allowKeys says whether API keys can open the docs of a group.
	async allowKeys( page , id , allowed ) {
		const { ask } = await this.open( page );
		await ask( "lists.keys" , { list: id , allowed } );
	},

	async changeGroup( page , input , isAsked = false , act = { action_id: Transport.newId() } ) {
		const context = await this.open( page );
		const [ id , changes ] = [ this.idOf( input ) , this.readForGroup( input ) ];
		if ( changes.some( ( { account , manages } ) => account === context.me && !manages ) ) throw this.refuse( "bad_input" , "Use groups.leave to leave a group." , 400 );
		const { members } = await this.group( context , id );
		if ( !members.some( ( { account , manages } ) => account === context.me && manages ) ) throw this.refuse( "not_allowed" , "Only somebody who manages the group can change it." );
		const after = this.apply( members , changes );
		if ( !isAsked ) await this.mayChange( page , context , id );
		if ( !isAsked ) await this.allow( page , context , members , after );
		await this.check( page , context , changes.filter( ( { can } ) => can !== null ) );
		await this.save( page , context , { id } , ( now ) => this.apply( now , changes ) , { share: {} , act: this.stepOf( act ) } );
		this.note( page , act );
		return this.groupMembers( page , { id } );
	},

	async leaveGroup( page , input , isAsked = false ) {
		const context = await this.open( page );
		const id = this.idOf( input );
		await this.group( context , id );
		if ( !isAsked ) await this.mayChange( page , context , id );
		await this.save( page , context , { id } , ( now ) => now.filter( ( { account } ) => account !== context.me ) );
		return {};
	},

	async renameGroup( page , input , isAsked = false ) {
		const [ id , name ] = [ this.idOf( input ) , Docs.text( input , "name" ) ];
		if ( !isAsked ) await this.mayChange( page , await this.open( page ) , id );
		await Docs.ask( page , "groups.rename" , { id , name } );
		return {};
	},

	async deleteGroup( page , input , isAsked = false ) {
		const id = this.idOf( input );
		if ( !isAsked ) await this.mayChange( page , await this.open( page ) , id );
		await Docs.ask( page , "groups.delete" , { id } );
		( await this.open( page ) ).lists.lists.delete( id );
		return {};
	},

	openPanel( page , input ) {
		const collection = Docs.collection( page , input );
		const id = Docs.checkId( Docs.text( input , "id" ) , "id" );
		return SharingPanel.ofDoc( page , collection , id );
	},

	openGroups( page , input ) {
		return ( input.id ?? null ) === null ? SharingPanel.groups( page ) : SharingPanel.ofGroup( page , this.idOf( input ) );
	},

	// Duties.

	// begin looks after the lists while a page is open.
	begin( page ) {
		clearTimeout( this.timer );
		const next = ( wait , isFirst = false ) => {
			this.timer = setTimeout( async () => {
				if ( page !== Page.current ) return;
				await this.keepUp( page , isFirst ).catch( ( error ) => console.error( error ) );
				if ( page === Page.current ) next( this.EVERY * ( 0.75 + Math.random() / 2 ) );
			} , wait );
		};
		next( this.AFTER , true );
	},

	// keepUp does what nobody has to be asked for: a new secret once somebody is off a list, the
	// secret for somebody who has keys only now, and the group of everyone. Only one tab does it.
	keepUp( page , switches = false ) {
		return navigator.locks.request( `lambda-lists ${page.me.id}` , { ifAvailable: true } , async ( lock ) => {
			if ( !lock ) return;
			const context = await this.open( page );
			const { items , lost , joins , everyone , links } = await context.ask( "lists.due" , {} );
			const works = [ links.length > 0 && ( () => Links.keepUp( context , links ) ) , ...lost.map( ( id ) => () => this.handOn( page , context , id ) ) , ...items.map( ( item ) => () => this.renew( page , context , item ) ) , everyone && ( () => this.gather( page , context , everyone ) ) , joins.length > 0 && ( () => this.welcome( page , context , joins ) ) ];
			for ( const work of works.filter( Boolean ) ) {
				if ( page !== Page.current ) return;
				// One that does not work keeps nothing else from it.
				try { await work(); } catch ( error ) { console.error( error ); }
			}
			if ( page !== Page.current ) return;
			await Picks.give( page , context ).catch( ( error ) => console.error( error ) );
			await Granting.keepUp( page ).catch( ( error ) => console.error( error ) );
			if ( !switches ) return;
			await Switching.run( page );
			await Picks.tidy( page );
		});
	},

	// sure gives those of whom this browser knows that they are who the host says.
	async sure( { me , ask } , accounts ) {
		const known = await Trust.of( me , ask , accounts );
		return accounts.filter( ( id ) => [ "own" , "vouched" , "seen" ].includes( known.get( id ).state ) );
	},

	async renew( page , context , { id , due , gone , waiting } ) {
		const { lists , ask } = context;
		await lists.load( ask , [ { id } ] , true );
		const members = lists.newest( id )?.members ?? [];
		await this.loadGroups( context , members , true );
		const named = members.filter( ( { group } ) => waiting.includes( group ) && !lists.isHosts( group ) ).map( ( { group } ) => group );
		const makers = new Set( await this.sure( context , [ ...new Set( named.map( ( group ) => lists.secretBy( group ) ) ) ] ) );
		const groups = named.filter( ( group ) => makers.has( lists.secretBy( group ) ) );
		const also = [ ...groups , ...await this.sure( context , waiting.filter( ( one ) => !members.some( ( { group } ) => group === one ) ) ) ];
		if ( !due && gone.length === 0 && also.length === 0 ) return;
		await this.save( page , context , { id } , ( now ) => now.filter( ( { account } ) => !gone.includes( account ) ) , { also , isQuiet: true } );
	},

	// handOn lets the first person on a list manage it who can, after everybody is gone who did.
	async handOn( page , context , id ) {
		const { lists , ask } = context;
		await lists.load( ask , [ { id } ] , true );
		const members = lists.newest( id ).members.filter( ( { account } ) => account );
		const names = await this.names( { ask } , members.map( ( { account } ) => account ) );
		const here = members.filter( ( { account } ) => names.has( account ) && !names.get( account ).is_gone );
		const next = here.find( ( { can } ) => can === "change" ) ?? here[ 0 ];
		if ( next ) await this.save( page , context , { id } , ( now ) => now.map( ( member ) => member.account === next.account ? this.manager( next.account ) : member ) , { isQuiet: true } );
	},

	// welcome puts whoever came with an invite into the groups that it was for. The host says who
	// that is, so without a question it takes an invite that this browser made and checked. For
	// anybody else it asks once.
	async welcome( page , context , joins ) {
		const { me , ask } = context;
		// Whoever made the invite can say that it is them. Another browser waits for that.
		await Letting.vouch().catch( ( error ) => console.error( error ) );
		for ( const { id , accounts } of joins ) {
			const ids = accounts.map( ( { account } ) => account );
			for ( const account of ids ) Trust.accounts.delete( `${me} ${account}` );
			const [ sure , known ] = [ await this.sure( context , ids ) , await Trust.of( me , ask , ids ) ];
			const [ members , asked ] = [ [] , [] ];
			for ( const member of accounts.filter( ( { account } ) => sure.includes( account ) ) ) {
				const { person , state } = known.get( member.account );
				const own = state === "vouched" && await Store.kept( "joins" , `${me} ${person}` );
				if ( own && own.includes( id ) ) members.push( member );
				else if ( !await Store.kept( "refused" , `${me} ${id} ${member.account}` ) ) asked.push( member );
			}
			if ( asked.length > 0 ) {
				const names = await this.names( context , [ id , ...asked.map( ( { account } ) => account ) ] );
				const text = Text.get( "sharing.join" , { group: this.nameOf( names , id ) , names: this.join( asked.map( ( { account } ) => this.nameOf( names , account ) ) ) } );
				const isYes = await Ask.show( Text.get( "sharing.join_heading" ) , text , Text.get( "sharing.join_yes" ) , Text.get( "ask.no" ) , { by: page } );
				// Whoever went to another page has not answered.
				if ( page !== Page.current ) return;
				if ( isYes ) members.push( ...asked );
				else for ( const { account } of asked ) Store.keep( "refused" , `${me} ${id} ${account}` , true );
			}
			if ( members.length === 0 ) continue;
			await this.group( context , id );
			await this.save( page , context , { id } , ( now ) => this.apply( now , members ) , { isQuiet: true } );
		}
	},

	// gather makes the group of everyone, and puts into it whoever is new.
	async gather( page , context , { id , accounts } ) {
		const { lists , ask , me } = context;
		await lists.load( ask , [ { id } ] , true );
		const old = lists.newest( id )?.members ?? [];
		if ( old.length > 0 && !old.some( ( { account , manages } ) => account === me && manages ) ) return;
		const sure = new Set( await this.sure( context , accounts.map( ( { account } ) => account ) ) );
		const had = new Set( old.map( ( { account } ) => account ) );
		const members = accounts.filter( ( { account } ) => sure.has( account ) || had.has( account ) ).map( ( { account , can , manages } ) => ( { account , can , ...manages && { manages } } ) );
		const isSame = members.length === old.length && members.every( ( member ) => old.some( ( one ) => ListText.isSameMember( one , member ) ) );
		if ( !isSame ) await this.save( page , context , { id , kind: "group" , name: "Everyone" } , () => members , { isQuiet: true } );
	},
};
