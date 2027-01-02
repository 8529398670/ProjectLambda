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
	// Which tab this is, for what only one part of it does at a time.
	tab: Transport.newId(),
	// Whom the person did not want to check, for what browsers do by themselves.
	declined: new Set(),
	// Lists that are getting a new secret right now, and those where the person goes on without one.
	freshening: new Map(),
	goesOn: new Set(),
	// What the person said about changes that older keys allow.
	older: new Map(),

	// open gives the lists of the account with which a page is open, and how the host is asked.
	async open( page ) {
		const lists = Shared.of( page.me.id , await Keys.of( page.me.id ) );
		return { lists , me: page.me.id , ask: ( verb , input , act ) => Docs.ask( page , verb , input , act ) };
	},

	// ofDoc runs a verb about who has a doc.
	async ofDoc( page , verb , input , act ) {
		const collection = Docs.collection( page , input , verb !== "docs.access" );
		// A lambda decides it there, and tells nobody who else there is.
		if ( collection.is_written ) Docs.collection( page , input , true );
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
	async names( { ask , me } , ids ) {
		const found = new Map();
		for ( let at = 0; at < ids.length; at += SharedLists.MOST ) {
			const { items } = await ask( "people.find" , { ids: ids.slice( at , at + SharedLists.MOST ) } );
			for ( const item of items ) found.set( item.id , item );
		}
		await Called.hear( await Firsts.of( "places" , me ) , [ ...found.values() ] );
		return found;
	},

	nameOf( found , id ) {
		const one = found.get( id );
		return one?.is_everyone ? Text.get( "sharing.everyone" ) : one?.name ?? Text.get( "sharing.somebody" );
	},

	// sayOf gives that for a question.
	sayOf( found , id ) {
		return Called.say( id , this.nameOf( found , id ) );
	},

	// sureOf asks if the name of one of these members or groups does not fit, whatever happens with them.
	// Nothing goes to anybody else in a group that only this person is in, so another one can have its name.
	// The question comes when somebody gets into it.
	sureOf( page , { me , lists } , members , groups = [] ) {
		const isAlone = ( id ) => Called.hasTwin( id ) && lists?.newest( id )?.members.every( ( { account } ) => account && lists.isMine( account ) );
		return Called.sure( page , [ ...groups , ...members.map( ( { account , group } ) => account ?? group ).filter( ( id ) => id !== me && !isAlone( id ) ) ] );
	},

	join( names ) {
		return new Intl.ListFormat( [] , { type: "conjunction" } ).format( names );
	},

	// check asks the person when nobody has checked yet that somebody is who the host says. A yes
	// counts from then on.
	async check( page , { ask , me , lists } , members ) {
		const groups = members.filter( ( { group } ) => group ).map( ( { group } ) => group );
		for ( const id of groups ) if ( !lists.newest( id ) || lists.isHosts( id ) ) throw lists.bad( id );
		await this.sureOf( page , { me , lists } , members );
		return this.checkAccounts( page , { ask , me } , [ ...this.accountsOf( lists , members ) , ...groups.map( ( id ) => lists.secretBy( id ) ) ] );
	},

	async checkAccounts( page , { ask , me } , accounts ) {
		const known = await Trust.of( me , ask , [ ...new Set( accounts ) ] );
		const isNew = [ ...known ].filter( ( [ , { state } ] ) => state === "new" );
		if ( isNew.length === 0 ) return;
		const names = await this.names( { ask , me } , isNew.map( ( [ id ] ) => id ) );
		const text = Text.get( "sharing.unchecked" , { names: this.join( isNew.map( ( [ id ] ) => this.sayOf( names , id ) ) ) } );
		const isYes = await Ask.show( Text.get( "sharing.unchecked_heading" ) , text , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo( isYes === false );
		for ( const [ , one ] of isNew ) Trust.accept( one );
	},

	// proven asks the person about a list whose last change may be from a device that somebody has removed
	// since. Nothing goes under it before that. If this account manages the list, a yes also gives it a new
	// secret, because the one that it has may be from there too.
	async proven( { lists , ask , me } , id ) {
		if ( lists.isProven( id ) || !lists.newest( id ) ) return;
		if ( this.declined.has( id ) ) lists.needProven( id );
		const isYes = await this.believe( { lists , ask , me } , id );
		if ( !isYes ) lists.needProven( id );
		if ( !lists.rights( id )?.manages || lists.isHosts( id ) ) return;
		await lists.save( ask , { id } , ( now ) => now , { isShut: true } );
		await Links.follow( { lists , ask , me } , id );
	},

	// fresh gives a list a new secret before something is saved under it, if it needs one and this account
	// manages it. If that does not work, whoever is off the list or had a device that was removed could go
	// on reading, so the person has to know.
	fresh( context , id ) {
		const { lists , ask } = context;
		const running = this.freshening.get( id );
		if ( running ) return running;
		const work = async () => {
			if ( lists.isHosts( id ) || !lists.rights( id )?.manages || await lists.wasFresh( id , ask ) ) return;
			const place = `${id} ${lists.number( id )} ${lists.keys.newest}`;
			if ( this.goesOn.has( place ) ) return;
			try {
				const gone = await Firsts.removed( lists.newest( id ).members.map( ( { account } ) => account ).filter( Boolean ) );
				await lists.save( ask , { id } , ( now ) => now.filter( ( { account } ) => !gone.includes( account ) ) );
				await Links.follow( context , id );
			} catch ( error ) {
				// Nothing else can be saved now either.
				if ( error instanceof HostError && Away.isLost( error ) ) throw error;
				console.error( error );
				const isYes = await Ask.show( Text.get( "sharing.not_fresh_heading" ) , Text.get( "sharing.not_fresh" ) , Text.get( "sharing.not_fresh_yes" ) , Text.get( "ask.no" ) );
				if ( !isYes ) throw this.saidNo();
				this.goesOn.add( place );
			}
		};
		const done = work().finally( () => this.freshening.delete( id ) );
		this.freshening.set( id , done );
		return done;
	},

	// A question that went away without an answer comes again, but only on another page.
	unanswered: [],

	skipped( page , forget ) {
		this.unanswered.push( { page , forget } );
	},

	askAgain() {
		const [ here , left ] = [ [] , [] ];
		for ( const one of this.unanswered ) ( Page.isShown( one.page ) ? here : left ).push( one );
		this.unanswered = here;
		for ( const { forget } of left ) forget();
	},

	// believe asks once in a tab for each version of a list.
	believe( { lists , ask , me } , id ) {
		return navigator.locks.request( `lambda-believe ${id} ${this.tab}` , async () => {
			for ( ; ; ) {
				if ( lists.isProven( id ) ) return true;
				this.askAgain();
				if ( this.declined.has( id ) ) return false;
				const { list , by , hash } = lists.lists.get( id ).versions.at( -1 );
				const names = await this.names( { ask , me } , [ ...new Set( [ id , by , ...list.members.map( ( { account , group } ) => account ?? group ) ] ) ] );
				const others = list.members.map( ( { account , group } ) => account ?? group ).filter( ( one ) => one !== me ).map( ( one ) => this.sayOf( names , one ) );
				const lines = [ Text.get( by === me ? "sharing.unproven_own" : "sharing.unproven" , { name: this.sayOf( names , by ) } ) , others.length > 0 ? Text.get( "sharing.unproven_with" , { names: this.join( others ) } ) : Text.get( "sharing.unproven_alone" ) , Text.get( "sharing.unproven_ask" ) ];
				const page = Page.current;
				const isYes = await Ask.show( Text.get( "sharing.unproven_heading" ) , lines.join( " " ) , Text.get( "sharing.unproven_yes" ) , Text.get( "ask.no" ) );
				// The yes is for what the question said. If something changed meanwhile, it asks again.
				if ( isYes && !await lists.accept( id , hash ) ) continue;
				if ( !isYes ) this.declined.add( id );
				if ( isYes === null ) this.skipped( page , () => this.declined.delete( id ) );
				return isYes === true;
			}
		});
	},

	// olderIsRight asks once in a tab about what API keys or lambdas of somebody changed by what an older key
	// of theirs allows.
	olderIsRight( { ask , me } , place , by , isBack = false ) {
		this.askAgain();
		if ( !this.older.has( place ) ) this.older.set( place , ( async () => {
			const names = await this.names( { ask , me } , [ by ] );
			const page = Page.current;
			const isYes = await Ask.show( Text.get( "sharing.older_heading" ) , Text.get( isBack ? "sharing.older_back" : by === me ? "sharing.older_own" : "sharing.older" , { name: this.sayOf( names , by ) } ) , Text.get( "sharing.unproven_yes" ) , Text.get( "ask.no" ) );
			if ( isYes === null ) this.skipped( page , () => this.older.delete( place ) );
			return isYes === true;
		})().catch( ( error ) => { this.older.delete( place ); throw error; } ) );
		return this.older.get( place );
	},

	// askShut asks before the host cannot open docs any more that it can open until now.
	async askShut( page ) {
		const isYes = await Ask.show( Text.get( "sharing.shut_heading" ) , Text.get( "sharing.shut" ) , Text.get( "sharing.go_on" ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo();
	},

	// save saves a list, and asks when its secret would go to somebody whom nobody has checked.
	// With `isQuiet`, which is for what the person did not start, a no holds until the page is
	// loaded again. With `isSilent` it asks nothing.
	async save( page , context , what , change , { isQuiet = false , isSilent = false , ...more } = {} ) {
		const isShut = await Picks.shuts( page , context , what.id , change );
		if ( isShut && !isQuiet ) await this.askShut( page );
		if ( !isQuiet && !isSilent ) {
			const list = context.lists.newest( what.id );
			const [ had , after ] = [ list?.members ?? [] , change( list?.members ?? [] ) ];
			const isSame = ( some , member ) => some.some( ( one ) => ListText.whoOf( one ) === ListText.whoOf( member ) && ListText.isSameMember( one , member ) );
			const changed = [ ...after.filter( ( member ) => !isSame( had , member ) ) , ...had.filter( ( member ) => !isSame( after , member ) ) ];
			// The group itself was picked by its name too.
			await this.sureOf( page , context , changed , list?.kind === "group" ? [ what.id ] : [] );
		}
		return this.insist( page , context , [ what.id ] , () => context.lists.save( context.ask , what , change , { ...more , isShut } ) , { isQuiet , isSilent } );
	},

	// insist saves one list or two, and asks what has to be asked before that works.
	async insist( page , context , ids , work , { isQuiet = false , isSilent = false } = {} ) {
		for ( ; ; ) {
			const before = ids.map( ( id ) => context.lists.newest( id )?.secret.number );
			try {
				const saved = await work();
				// Whoever left has no list any more.
				for ( const [ at , id ] of ids.entries() ) if ( before[ at ] && context.lists.newest( id )?.secret.number > before[ at ] ) await Links.follow( context , id );
				return saved;
			} catch ( error ) {
				if ( error.code === "unproven_list" && !isQuiet ) {
					// The one that is saved gets a new secret now if it needs one. A group on it does not.
					const { list } = error.details;
					if ( !ids.includes( list ) ) await this.proven( context , list );
					else if ( !await this.believe( context , list ) ) throw error;
					continue;
				}
				if ( error.code !== "unchecked" || isSilent ) throw error;
				const { accounts } = error.details;
				if ( isQuiet && accounts.some( ( id ) => this.declined.has( id ) ) ) throw error;
				try {
					await this.checkAccounts( page , context , accounts );
				} catch ( no ) {
					if ( isQuiet && no.isNo ) for ( const id of accounts ) this.declined.add( id );
					throw no;
				}
			}
		}
	},

	// changeGroups changes one group, or two of them in one step. `changes` has { id , members } for
	// each, where a member without rights goes.
	async changeGroups( page , changes ) {
		if ( changes.length === 1 ) return this.changeGroup( page , { id: changes[ 0 ].id , members: changes[ 0 ].members } , true );
		const context = await this.open( page );
		const parts = [];
		for ( const { id , members: wanted } of changes ) {
			const { members } = await this.group( context , id );
			if ( !members.some( ( { account , manages } ) => context.lists.isMine( account ) && manages ) ) throw this.refuse( "not_allowed" , "Only somebody who manages the group can change it." );
			const change = ( now ) => this.apply( now , wanted );
			parts.push( { id , change , isShut: await Picks.shuts( page , context , id , change ) } );
		}
		if ( parts.some( ( { isShut } ) => isShut ) ) await this.askShut( page );
		const added = changes.flatMap( ( { members } ) => members.filter( ( { can } ) => can !== null ) );
		await this.check( page , context , added );
		await this.sureOf( page , context , added , changes.map( ( { id } ) => id ) );
		return this.insist( page , context , changes.map( ( { id } ) => id ) , () => context.lists.move( context.ask , parts ) );
	},

	// allow asks once for each app and person or group before a page gives something to them, and
	// once more before it lets them manage it.
	async allow( page , context , before , after ) {
		const { me } = context;
		const had = new Map( before.map( ( member ) => [ ListText.whoOf( member ) , member ] ) );
		const added = after.filter( ( member ) => {
			const old = had.get( ListText.whoOf( member ) );
			return !context.lists.isMine( member.account ) && ( !old || member.manages && !old.manages );
		});
		const place = ( { account , group , manages } ) => `${account ?? group}${manages ? " manages" : ""}`;
		const asked = await this.notGiven( page , me , added , place );
		if ( asked.length === 0 ) return;
		const names = await this.names( context , asked.map( ( { account , group } ) => account ?? group ) );
		const said = ( some ) => this.join( some.map( ( { account , group } ) => this.sayOf( names , account ?? group ) ) );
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
	saidNo( isNo = true ) {
		return Object.assign( this.refuse( "not_allowed" , "The person did not want that." ) , { isAnswer: true , isNo } );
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
		await this.ask( page , "sharing.ask_group_heading" , Text.get( "sharing.ask_group" , { app: page.app.name , group: this.sayOf( names , id ) } ) , "sharing.ask_group_yes" );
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
	async membersOf( { me , lists , ask } , item ) {
		// What came with a merged account is shared by the one that stands for it, and goes back without that.
		if ( !item.list ) return [ this.manager( Trust.isSelf( me , item.owner ) ? me : item.owner ) ];
		await lists.load( ask , [ { id: item.list.id } ] , true );
		const list = lists.newest( item.list.id );
		if ( !list ) throw Docs.noDoc();
		return list.kind === "group" ? [ { group: list.id , can: "change" } ] : list.members;
	},

	rightsOf( { lists , me } , item ) {
		const own = item.list ? lists.rights( item.list.id ) : { can: "change" , manages: true };
		if ( !own ) throw Docs.noDoc();
		return { can: own.can , manages: own.manages || own.can === "change" && Trust.isSelf( me , item.owner ) };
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

	// note remembers that something was shared, which can be taken back. Of a doc that only went under
	// another list, `isSure` is false. `share` says of which doc or group it was, who got something, and who had what `before`.
	note( page , { part_of , action_id } = {} , isSure = true , share = null ) {
		if ( page.done && action_id ) Undo.note( page , part_of ?? action_id , [ action_id ] , isSure , share && { of: share.of , ...share.in && { in: share.in } , who: share.with.map( ( { account , group } ) => {
			const who = account ? { account } : { group };
			const { can , manages , until } = ListText.member( { members: share.before } , ListText.whoOf( who ) ) ?? {};
			return { ...who , ...can && { had: { can , manages , until } } };
		})});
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
		// The doc can go under a new list, which does not say who was taken off.
		await this.sureOf( page , context , changes );
		if ( item.sealed ) await this.check( page , context , added );
		if ( item.sealed && !item.list && await Picks.closes( page , context , before , after ) ) await this.askShut( page );
		const share = !isGiving && { share: { collection: collection.name , doc: item.uuid } , act: this.stepOf( act ) };
		const list = await this.saveOwn( page , context , collection , item , ( now ) => this.apply( now , changes ) , after , share || {} );
		if ( item.list?.id !== list ) await this.move( page , collection , item , list , act );
		if ( share ) this.note( page , act , true , { of: item.uuid , in: collection.name , with: changes , before } );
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
			if ( known && ( !lists.isManagedBy( known , me ) || !isCurrent && !lists.isMine( lists.secretBy( id ) ) ) ) continue;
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
		if ( list !== item.list.id ) await this.move( page , collection , item , list , act , true );
		return { collection: collection.name , id: item.id , uuid , deleted: false };
	},

	// stillHave gives the names of whoever still has more of docs or groups than before `shares`, and
	// whether something could not be looked at. The host can say that it took something back and leave it.
	async stillHave( page , shares ) {
		const context = await this.open( page );
		const { lists , ask , me } = context;
		const found = [];
		let isUnsure = false;
		for ( const { of , in: name , who } of shares ) {
			let item = null;
			if ( name ) {
				// The tab can have loaded again since, and know none of the docs.
				const collection = Docs.collection( page , { collection: name } , true );
				await Docs.sync( page , collection );
				( { item } = Docs.copy( page , collection ).docs.get( of ) ?? {} );
				if ( !item ) isUnsure ||= !await Docs.isPlain( page , collection );
				// Nobody signs who has a doc that the host can read. Nobody signs when one ends either, so
				// that alone says nothing.
				if ( !item || item.deleted || !item.sealed ) continue;
			}
			const id = name ? item.list?.id : of;
			if ( !id ) continue;
			await lists.load( ask , [ { id } ] , true );
			const list = lists.newest( id );
			if ( !list || lists.isHosts( id ) ) continue;
			const more = who.filter( ( { had , ...one } ) => {
				const now = ListText.member( list , ListText.whoOf( one ) );
				if ( !now || lists.isMine( now.account ) || ListText.isOver( now , Date.now() ) ) return false;
				return !had || !ListText.isSameMember( now , this.least( now , { ...had , until: had.until ?? undefined } ) );
			});
			found.push( ...( await this.show( context , more.map( ( one ) => ListText.member( list , ListText.whoOf( one ) ) ) , true ) ).map( ( { name } ) => name ) );
		}
		return { names: [ ...new Set( found ) ] , isUnsure };
	},

	least( { can , manages = false , until , ...who } , before ) {
		const ends = [ until , before.until ].filter( Boolean ).sort( ( one , other ) => Date.parse( one ) - Date.parse( other ) );
		const right = ListText.RIGHTS[ Math.min( ListText.RIGHTS.indexOf( can ) , ListText.RIGHTS.indexOf( before.can ) ) ];
		return { ...who , can: right , ...manages && before.manages && { manages: true } , ...ends.length > 0 && { until: ends[ 0 ] } };
	},

	// move puts a doc under a list, or under a group. With `isBack` it is a part of taking that back.
	async move( page , collection , item , list , act = {} , isBack = false ) {
		const step = this.stepOf( act );
		const change = item.sealed && this.moving( collection , item , list );
		const done = change ? ( await Docs.inTurn( [ change ] , () => Docs.write( page , [ change ] , step ) ) )[ 0 ] : await Docs.ask( page , "docs.move" , { collection: collection.name , id: item.id , list } , step );
		if ( !isBack ) this.note( page , step , false );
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
			const step = this.stepOf( act );
			await Docs.inTurn( changes , () => Docs.write( page , changes , step ) );
			this.note( page , step , false );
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
		if ( lists.newest( item.list.id ).kind === "group" || !members.some( ( { account } ) => lists.isMine( account ) ) ) throw this.refuse( "bad_list" , "You have this doc through a group." , 400 );
		await this.goOff( page , context , item.list.id , { isOpen: !item.sealed } );
		Docs.copy( page , collection ).loseList( item.list.id );
		return {};
	},

	// goOff takes this account off a list, and then each one that was merged into it. Whoever does not manage
	// the list takes off only one at a time.
	async goOff( page , context , id , more = {} ) {
		const { lists } = context;
		for ( let left = this.TRIES; left > 0; left-- ) {
			const members = lists.newest( id )?.members ?? [];
			const own = members.filter( ( { account } ) => account && lists.isMine( account ) ).map( ( { account } ) => account );
			if ( own.length === 0 ) return;
			const gone = lists.isManagedBy( lists.newest( id ) , context.me ) ? own : [ lists.actsAs( lists.newest( id ) , context.me ) ];
			await this.save( page , context , { id } , ( now ) => now.filter( ( { account } ) => !gone.includes( account ) ) , more );
		}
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
			await this.ask( page , "sharing.ask_give_heading" , Text.get( keep ? "sharing.ask_give" : "sharing.ask_give_all" , { app: page.app.name , name: this.sayOf( names , account ) } ) , "sharing.give" );
		}
		await this.change( page , context , collection , id , [ this.manager( account ) ] , act , true , true );
		await context.ask( "docs.give" , { collection: collection.name , id , account } , act );
		if ( !keep && account !== context.me ) await this.leave( page , collection , id );
		if ( account !== context.me ) Undo.noteGiven( page , act );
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
		if ( group === null ) await this.mayBeSeen( page , context , collection , id );
		return can === null ? id : this.listOf( page , context , collection , id , can );
	},

	// mayBeSeen asks if the host says something else than before about who sees the new docs of a
	// collection. Nobody signs that.
	async mayBeSeen( page , context , collection , id ) {
		if ( await Firsts.isSeenBySame( page.instance.id , collection ) ) return;
		const names = await this.names( context , [ id ] );
		const can = collection.others_can ?? ( collection.seen_by === "everyone" ? "read" : "change" );
		const text = Text.get( `sharing.seen_${can}` , { collection: collection.name , group: collection.seen_by === "everyone" ? Text.get( "sharing.everyone" ) : this.sayOf( names , id ) } );
		const isYes = await Ask.show( Text.get( "sharing.seen_heading" ) , text , Text.get( "sharing.seen_yes" ) , Text.get( "ask.no" ) , { by: page } );
		if ( !isYes ) throw this.saidNo( isYes === false );
		await Firsts.keepSeenBy( page.instance.id , [ collection ] , true );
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

	async groupNamed( { ask , me } , name , isSetting = false ) {
		if ( ListText.isId( name ) ) return name;
		const { items } = await ask( "groups.list" , {} );
		await Called.hear( await Firsts.of( "places" , me ) , items );
		// Anybody can give a group any name, so only some count, and two with the same one do not.
		const named = items.filter( ( one ) => one.name === name && ( one.is_admins || !isSetting && one.is_own_name ) );
		return named.length === 1 ? named[ 0 ].id : null;
	},

	// Groups.

	async find( page , input ) {
		const { items } = await Docs.ask( page , "people.find" , input );
		await Called.hear( page.instance.id , items );
		return { items: items.map( ( one ) => one.is_everyone ? { ...one , name: Text.get( "sharing.everyone" ) } : one ) };
	},

	async groups( page , input = {} ) {
		const { items } = await Docs.ask( page , "groups.list" , input );
		await Called.hear( page.instance.id , items );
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
		await Called.learn( page.instance.id , id , name );
		await this.save( page , context , { id , kind: "group" , name } , () => members , { share: {} , act: this.stepOf( act ) } );
		if ( members.length > 1 ) this.note( page , act , true , { of: id , with: members , before: [] } );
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
		if ( !members.some( ( { account , manages } ) => context.lists.isMine( account ) && manages ) ) throw this.refuse( "not_allowed" , "Only somebody who manages the group can change it." );
		const after = this.apply( members , changes );
		if ( !isAsked ) await this.mayChange( page , context , id );
		if ( !isAsked ) await this.allow( page , context , members , after );
		await this.check( page , context , changes.filter( ( { can } ) => can !== null ) );
		await this.save( page , context , { id } , ( now ) => this.apply( now , changes ) , { share: {} , act: this.stepOf( act ) } );
		this.note( page , act , true , { of: id , with: changes , before: members } );
		return this.groupMembers( page , { id } );
	},

	async leaveGroup( page , input , isAsked = false ) {
		const context = await this.open( page );
		const id = this.idOf( input );
		await this.group( context , id );
		if ( !isAsked ) await this.mayChange( page , context , id );
		await this.goOff( page , context , id );
		return {};
	},

	async renameGroup( page , input , isAsked = false ) {
		const [ id , name ] = [ this.idOf( input ) , Docs.text( input , "name" ) ];
		const context = await this.open( page );
		if ( !isAsked ) await this.mayChange( page , context , id );
		await this.sureOf( page , context , [] , [ id ] );
		await Docs.ask( page , "groups.rename" , { id , name } );
		await Called.learn( page.instance.id , id , name.trim() );
		return {};
	},

	async deleteGroup( page , input , isAsked = false ) {
		const id = this.idOf( input );
		const context = await this.open( page );
		if ( !isAsked ) await this.mayChange( page , context , id );
		await this.sureOf( page , context , [] , [ id ] );
		await Docs.ask( page , "groups.delete" , { id } );
		context.lists.lists.delete( id );
		await Called.forgetOne( id );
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
		Called.hearOwn( [ { ...page.me , instance: page.instance.name } ] ).catch( ( error ) => console.error( error ) );
		const next = ( wait , isFirst = false ) => {
			this.timer = setTimeout( async () => {
				if ( page !== Page.current ) return;
				for ( const side of Sides.all( page ) ) await this.keepUp( side , isFirst ).catch( ( error ) => console.error( error ) );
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
			await Renewing.finish( page.me.id )?.catch( ( error ) => console.error( error ) );
			await this.askFirst( page , context ).catch( ( error ) => console.error( error ) );
			if ( !Page.isShown( page ) ) return;
			const { items , lost , joins , everyone , links } = await context.ask( "lists.due" , {} );
			const works = [ links.length > 0 && ( () => Links.keepUp( context , links ) ) , ...lost.map( ( id ) => () => this.handOn( page , context , id ) ) , ...items.map( ( item ) => () => this.renew( page , context , item ) ) , () => this.takeOff( page , context ) , everyone && ( () => this.gather( page , context , everyone ) ) , joins.length > 0 && ( () => this.welcome( page , context , joins ) ) ];
			for ( const work of works.filter( Boolean ) ) {
				if ( !Page.isShown( page ) ) return;
				// One that does not work keeps nothing else from it.
				try { await work(); } catch ( error ) { console.error( error ); }
			}
			if ( !Page.isShown( page ) ) return;
			await Picks.give( page , context ).catch( ( error ) => console.error( error ) );
			await Granting.keepUp( page ).catch( ( error ) => console.error( error ) );
			// A move can wait for copies.
			await Copies.keepUp().catch( ( error ) => console.error( error ) );
			Mirrors.watch().catch( ( error ) => console.error( error ) );
			await Carrying.keepUp( page ).catch( ( error ) => console.error( error ) );
			await Union.keepUp().catch( ( error ) => console.error( error ) );
			// The question can stand for long, and nothing waits for it.
			ShareAgain.keepUp( page ).catch( ( error ) => console.error( error ) );
			if ( !switches ) return;
			await Switching.run( page );
			await Picks.tidy( page );
		});
	},

	// askFirst asks about what another browser of this person did, before anything asks about the same
	// people. New secrets wait for no answer, as far as they need none.
	async askFirst( page , context ) {
		if ( !await Firsts.of( "unsure" , page.me.id ) ) return;
		const { items } = await context.ask( "lists.due" , {} );
		for ( const item of items ) await this.renew( page , context , item , true ).catch( ( error ) => console.error( error ) );
		await this.takeOff( page , context , true );
		const { links } = await context.ask( "lists.due" , {} );
		if ( links.length > 0 ) await Links.keepUp( context , links ).catch( ( error ) => console.error( error ) );
		await Renewing.askAbout( page.me.id );
	},

	// sure gives those of whom this browser knows that they are who the host says.
	async sure( { me , ask } , accounts ) {
		const [ known , gone ] = [ await Trust.of( me , ask , accounts ) , await Firsts.removed( accounts ) ];
		return accounts.filter( ( id ) => [ "own" , "vouched" , "seen" ].includes( known.get( id ).state ) && !gone.includes( id ) );
	},

	// takeOff takes whoever was removed in this browser off the lists that it has open, and gives those
	// a new secret that need one, also if the host says nothing of it.
	async takeOff( page , context , isSilent = false ) {
		const { lists } = context;
		for ( const id of [ ...lists.lists.keys() ] ) {
			const accounts = ( lists.newest( id )?.members ?? [] ).map( ( { account } ) => account ).filter( Boolean );
			if ( accounts.length === 0 || !lists.rights( id )?.manages || lists.isHosts( id ) ) continue;
			if ( ( await Firsts.removed( accounts ) ).length === 0 && !await lists.isDue( id , context.ask ) ) continue;
			// One that does not work keeps no other from it.
			await this.renew( page , context , { id , due: false , gone: [] , waiting: [] } , isSilent ).catch( ( error ) => console.error( error ) );
		}
	},

	async renew( page , context , { id , due , gone: ended , waiting } , isSilent = false ) {
		const { lists , ask , me } = context;
		await lists.load( ask , [ { id } ] , true );
		const members = lists.newest( id )?.members ?? [];
		// Whoever waits has keys now, and this tab can know them from before that.
		for ( const account of waiting ) if ( Trust.accounts.get( `${me} ${account}` )?.newest === 0 ) Trust.accounts.delete( `${me} ${account}` );
		const gone = [ ...ended , ...await Firsts.removed( members.map( ( { account } ) => account ).filter( Boolean ) ) ];
		await this.loadGroups( context , members , true );
		const named = members.filter( ( { group } ) => waiting.includes( group ) && !lists.isHosts( group ) ).map( ( { group } ) => group );
		const makers = new Set( await this.sure( context , [ ...new Set( named.map( ( group ) => lists.secretBy( group ) ) ) ] ) );
		const groups = named.filter( ( group ) => makers.has( lists.secretBy( group ) ) );
		const also = [ ...groups , ...await this.sure( context , waiting.filter( ( one ) => !members.some( ( { group } ) => group === one ) ) ) ];
		if ( !due && gone.length === 0 && also.length === 0 && !await lists.isDue( id , ask ) ) return;
		await this.save( page , context , { id } , ( now ) => now.filter( ( { account } ) => !gone.includes( account ) ) , { also , isQuiet: true , isSilent } );
	},

	// handOn lets the first person on a list manage it who can, after everybody is gone who did. It
	// asks, unless this browser knows by itself that they are gone and who is next.
	async handOn( page , context , id ) {
		const { lists , ask , me } = context;
		await lists.load( ask , [ { id } ] , true );
		const members = lists.newest( id ).members.filter( ( member ) => member.account && !ListText.isOver( member , Date.now() ) );
		const names = await this.names( { ask , me } , [ id , ...members.map( ( { account } ) => account ) ] );
		const removed = await Firsts.removed( members.map( ( { account } ) => account ) );
		const left = members.filter( ( { account } ) => !removed.includes( account ) );
		const first = ( some ) => some.find( ( { can } ) => can === "change" ) ?? some[ 0 ];
		const next = first( left.filter( ( { account } ) => names.has( account ) && !names.get( account ).is_gone ) );
		// Whoever is there still manages it, whatever the host says.
		if ( !next || next.manages || left.some( ( { account , manages } ) => lists.isMine( account ) && manages ) ) return;
		const isSure = !left.some( ( { manages } ) => manages ) && next === first( left ) && !next.until;
		if ( !isSure ) {
			const refused = `${me} ${id} ${next.account} manages`;
			if ( await Firsts.of( "refused" , refused ) ) return;
			const gone = members.filter( ( { manages } ) => manages ).map( ( { account } ) => this.sayOf( names , account ) );
			const what = lists.newest( id ).kind === "group" ? Text.get( "sharing.hand_on_group" , { group: this.sayOf( names , id ) } ) : Text.get( "sharing.hand_on_doc" );
			const isYes = await Ask.show( Text.get( "sharing.hand_on_heading" ) , Text.get( "sharing.hand_on" , { gone: this.join( gone ) , name: this.sayOf( names , next.account ) , what } ) , Text.get( "sharing.hand_on_yes" ) , Text.get( "ask.no" ) , { by: page } );
			if ( !Page.isShown( page ) ) return;
			if ( isYes === null ) return;
			if ( !isYes ) return Firsts.keep( "refused" , refused , true );
		}
		await this.save( page , context , { id } , ( now ) => now.map( ( member ) => member.account === next.account ? this.manager( next.account ) : member ) , { isQuiet: true } );
	},

	// welcome puts whoever came with an invite into the groups that it was for. The host says who
	// that is, so without a question it takes an invite that this browser made and checked, with the
	// right that the invite gives. For anybody else it asks once.
	async welcome( page , context , joins ) {
		const { me , ask } = context;
		// Whoever made the invite can say that it is them. Another browser waits for that.
		await Letting.vouch().catch( ( error ) => console.error( error ) );
		for ( const { id , accounts: given } of joins ) {
			await context.lists.load( ask , [ { id } ] , true );
			const group = context.lists.newest( id );
			if ( group?.kind !== "group" || !context.lists.rights( id )?.manages ) continue;
			// Whoever is in it already keeps the right that they have.
			const accounts = given.filter( ( { account } ) => !ListText.member( group , `account ${account}` ) ).map( ( { account , can } ) => ( { account , can: can === "change" ? "change" : "read" } ) );
			const ids = accounts.map( ( { account } ) => account );
			for ( const account of ids ) Trust.accounts.delete( `${me} ${account}` );
			const [ sure , known ] = [ await this.sure( context , ids ) , await Trust.of( me , ask , ids ) ];
			const [ members , asked ] = [ [] , [] ];
			for ( const member of accounts.filter( ( { account } ) => sure.includes( account ) ) ) {
				const { person , state } = known.get( member.account );
				const own = state === "vouched" && await Store.kept( "joins" , `${me} ${person}` );
				// Whoever was in it before was taken out, and the host could say later that they still wait.
				const wasIn = context.lists.lists.get( id ).versions.some( ( { list } ) => ListText.member( list , `account ${member.account}` ) );
				if ( own?.groups?.includes( id ) && !wasIn ) members.push( { ...member , can: own.can === "change" ? member.can : "read" } );
				else if ( !await Store.kept( "refused" , `${me} ${id} ${member.account}` ) ) asked.push( member );
			}
			if ( asked.length > 0 ) {
				const names = await this.names( context , [ id , ...asked.map( ( { account } ) => account ) ] );
				const said = ( some ) => this.join( some.map( ( { account } ) => this.sayOf( names , account ) ) );
				const changing = asked.filter( ( { can } ) => can === "change" );
				const lines = [ Text.get( "sharing.join" , { group: this.sayOf( names , id ) , names: said( asked ) } ) , changing.length > 0 && Text.get( "sharing.join_change" , { names: said( changing ) } ) ];
				const isYes = await Ask.show( Text.get( "sharing.join_heading" ) , lines.filter( Boolean ).join( " " ) , Text.get( "sharing.join_yes" ) , Text.get( "ask.no" ) , { by: page } );
				// Whoever went to another page has not answered.
				if ( !Page.isShown( page ) ) return;
				if ( isYes ) members.push( ...asked );
				else if ( isYes === false ) for ( const { account } of asked ) Store.keep( "refused" , `${me} ${id} ${account}` , true );
			}
			if ( members.length === 0 ) continue;
			await this.save( page , context , { id } , ( now ) => [ ...now , ...members.filter( ( member ) => !now.some( ( one ) => ListText.whoOf( one ) === ListText.whoOf( member ) ) ) ] , { isQuiet: true } );
		}
	},

	// gather makes the group of everyone, and puts into it whoever is new.
	async gather( page , context , { id , accounts } ) {
		const { lists , ask , me } = context;
		// The host could name another group here, or the list of a doc.
		if ( id !== Crypt.listFor( "list.everyone" , [ page.instance.id ] ) ) throw lists.bad( id );
		await lists.load( ask , [ { id } ] , true );
		const old = lists.newest( id )?.members ?? [];
		if ( old.length > 0 && !old.some( ( { account , manages } ) => account === me && manages ) ) return;
		const sure = new Set( await this.sure( context , accounts.map( ( { account } ) => account ) ) );
		const gone = await Firsts.removed( old.map( ( { account } ) => account ) );
		const had = new Set( old.map( ( { account } ) => account ).filter( ( account ) => !gone.includes( account ) ) );
		const members = accounts.filter( ( { account } ) => sure.has( account ) || had.has( account ) ).map( ( { account , can , manages } ) => ( { account , can , ...manages && { manages } } ) );
		const isSame = members.length === old.length && members.every( ( member ) => old.some( ( one ) => ListText.isSameMember( one , member ) ) );
		if ( !isSame ) await this.save( page , context , { id , kind: "group" , name: "Everyone" } , () => members , { isQuiet: true } );
	},
};
