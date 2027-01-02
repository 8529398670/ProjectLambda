// The page that is open: its key, its views, and what it may ask for.
const Page = {
	// Everything a page can use, besides page.go. The host checks it as well.
	verbs: new Set( [
		"docs.get" , "docs.create" , "docs.set" , "docs.replace" , "docs.remove" , "docs.delete" , "docs.list" , "docs.query" , "docs.batch",
		"docs.add_to_number" , "docs.add_to_list" , "docs.remove_from_list",
		"docs.access" , "docs.share" , "docs.leave" , "docs.give" , "docs.put_in_group",
		"links.make" , "links.list" , "links.stop" , "boxes.make" , "boxes.list" , "boxes.close" , "entries.add" , "entries.list" , "entries.delete",
		"docs.trash" , "docs.restore" , "docs.purge" , "docs.copies" , "docs.go_back",
		"files.put" , "files.get" , "files.list" , "files.rename" , "files.delete" , "files.trash" , "files.restore" , "files.purge",
		"lambdas.call" , "lambdas.start" , "lambdas.status" , "lambdas.result" , "lambdas.cancel" , "lambdas.jobs" , "lambdas.log" , "lambdas.follow",
		"logs.write" , "people.me" , "host.describe",
		"page.say" , "page.ask" , "page.ask_text" , "page.save_file",
		"page.announce" , "page.bar" , "page.back" , "page.forward" , "page.shortcuts",
		"groups.create" , "groups.list" , "groups.members" , "groups.change" , "groups.leave" , "groups.rename" , "groups.delete" , "people.find",
		"page.share" , "page.report" , "page.ask_access" , "page.groups" , "page.copies",
		"channels.open" , "channels.close" , "channels.send" , "page.waiting",
		"notices.send",
		"schedules.save" , "schedules.list" , "schedules.run" , "schedules.pause" , "schedules.resume" , "schedules.delete",
		"services.list" , "services.connect" , "services.disconnect",
		"page.undo" , "page.redo" , "page.history" , "page.step" , "page.listen",
		"camera.photo" , "camera.video" , "camera.code" , "sound.record" , "place.once" , "place.follow" , "awake.on" , "awake.off",
		"screen.full" , "screen.part",
	]),

	// How many requests of one page can wait at once.
	mostWaiting: 100,

	// How long before its end a key is replaced.
	renewBefore: 2 * 60 * 1000,

	// How long the name of an action can be, in characters.
	LONGEST_LABEL: 200,

	current: null,

	// The doc that the next page is opened for, if a search on the home screen led there.
	wanted: null,

	// Changes of the address go one after the other, because going back takes a
	// moment.
	going: Promise.resolve(),
	isGoingBack: false,

	// ask finds the page of an address and gets a key for it.
	async ask( path , account = Switch.id ) {
		const time_zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
		const envelope = await Transport.ask( { verb: "session.open_page" , input: { path , time_zone , account } } );
		if ( envelope.result?.restored && !await Device.allow( envelope.result.restored ) ) return this.refused();
		if ( envelope.result?.me ) {
			await Device.hear( envelope.result.person );
			await Picks.take( envelope.result.me.id , envelope.result.pick );
			try { await Firsts.check( envelope.result ); } catch ( error ) {
				if ( !( error instanceof HostError ) ) throw error;
				return Transport.failed( error.status , error.code , error.message , { source: error.source } );
			}
			envelope.result.sides = await this.sidesOf( envelope.result );
		}
		return envelope;
	},

	// sidesOf leaves out a linked instance that is not what this browser knows of it. The page opens
	// without it.
	async sidesOf( { sides = [] , pick } ) {
		const found = [];
		for ( const side of sides ) {
			try {
				await Picks.take( side.me.id , pick );
				await Firsts.check( side );
				found.push( side );
			} catch ( error ) { console.error( error ); }
		}
		return found;
	},

	// refused is for when somebody does not go on with a host that was put back.
	refused() {
		return Transport.failed( 409 , "not_accepted" , Text.get( "restored.refused" ) );
	},

	// isFor stops if the host gives another account than the one that something is for. It does
	// that for a page if the account cannot open it any more. What is signed and sealed with that
	// page would be the other account's.
	isFor( opened , account ) {
		if ( opened.me.id !== account ) throw new HostError( 409 , { code: "other_account" , message: "The host gave another account than the one this is for." , source: "browser" } );
	},

	// openApart gives a page for a screen of the shell that needs its docs. No frame shows it.
	async openApart( path , account ) {
		const envelope = await this.ask( path , account );
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		const opened = envelope.result;
		if ( opened.address ) return opened;
		if ( account ) this.isFor( opened , account );
		const start = opened.base + ( opened.page === "/" ? "" : opened.page );
		const page = { ...opened , start , renewing: null , isApart: true , sides: [] };
		this.takeKey( page , opened );
		Sides.take( page , opened.sides );
		return page;
	},

	// openData gives a page for docs that no page of an app is asked for: those of an app for its
	// readable export, or those that an import is about.
	openData( input ) {
		return this.openWith( "data.key" , input );
	},

	// openAccount gives one for all that an account of whoever is here can open.
	openAccount( account ) {
		return this.openWith( "api_keys.page" , { account } );
	},

	// openBare gives one with which only the host can be asked, also while no key is open yet.
	async openBare( account ) {
		const askKey = async () => {
			const found = await Transport.send( "api_keys.page" , { account } );
			this.isFor( found , account );
			return found;
		};
		const opened = await askKey();
		const page = { ...opened , start: "" , renewing: null , isApart: true , askKey };
		this.takeKey( page , opened );
		return page;
	},

	async openWith( verb , input ) {
		let { account } = input;
		const askKey = async () => {
			const found = await Transport.send( verb , input );
			account ??= found.me.id;
			this.isFor( found , account );
			await Picks.take( found.me.id , found.pick );
			await Firsts.check( found );
			return found;
		};
		const opened = await askKey();
		const page = { ...opened , start: "" , renewing: null , isApart: true , askKey };
		this.takeKey( page , opened );
		return page;
	},

	// again loads a page anew at the place where it was, once nothing is lost by that.
	async again( page ) {
		if ( page !== this.current || !await Shell.mayLose() || page !== this.current ) return;
		if ( !page.keptHere && ( Away.isAway || typeof Frame.source !== "string" ) ) {
			// Without the host its files are only in this browser, and with it they come from the host again.
			const source = Away.isAway ? await this.keptOf( page ) : this.addressOfFiles( page );
			if ( !source || page !== this.current ) return;
			Frame.source = source;
		}
		await Frame.again( ( place ) => { page.place = place; } );
	},

	async keptOf( page ) {
		const kept = await SavedPages.find( this.pathOf( page , page.view ) );
		return kept?.version === page.version ? kept.keptHere : null;
	},

	// isOpen says whether a page can go on with what it does. One that no frame shows goes on
	// until it is done.
	isOpen( page ) {
		return page.isApart || this.isShown( page );
	},

	// isShown says whether the frame shows a page, or the one that it is a side of.
	isShown( page ) {
		return Boolean( page ) && ( page.main ?? page ) === this.current;
	},

	show( opened , found = null ) {
		const start = opened.base + ( opened.page === "/" ? "" : opened.page );
		const page = { ...opened , start , waiting: 0 , renewing: null , sides: [] , known: new Map() };
		// One from this browser has no key, and gets it once the host is back.
		if ( opened.keptHere ) Object.assign( page , { key: null , renewAt: Infinity , collections: Picks.hold( page , opened.collections ) } ); else this.takeKey( page , opened );
		Sides.take( page , opened.sides );
		Undo.begin( page );
		this.current = page;
		Live.begin( page );
		Waiting.begin();
		Connectors.follow();
		// Whoever has only a link has no account, and so nothing that belongs to one.
		if ( !page.link ) {
			Switch.take( page );
			Past.join( page );
			Sharing.begin( page );
			Object.assign( Trash , { path: start || "/" , account: page.me.id } );
			Themes.take( opened.look );
		}
		Shortcuts.open( opened );
		// The host reads some addresses that it would write in another way.
		const path = this.pathOf( page , page.view );
		if ( path !== Visits.path() ) history.replaceState( history.state , "" , Visits.whole( path ) );
		Frame.open( page.keptHere ?? this.addressOfFiles( page ) , page.app.name , {
			allow: Uses.allowOf( page ),
			greet: () => {
				Uses.end();
				Shortcuts.again();
				Bar.hide( false );
				Undo.forget( page );
				Live.forget( page );
				const { place } = page;
				page.place = null;
				const doc = found;
				found = null;
				return { place , found: doc , isOnline: !Away.isAway , view: page.view , text: page.text , words: Text.part( "pieces" ) , me: page.me , app: page.app , instance: page.instance , link: Visits.show( page ) , theme: Themes.forPage() , shortcuts: Shortcuts.forPage().host };
			},
			answer: ( message , tell , signal ) => this.answer( page , message , tell , signal ),
			press: ( id ) => { if ( page === this.current ) Shortcuts.run( id ); },
		});
	},

	addressOfFiles( { files } ) {
		return `${location.origin}${files}index.html`;
	},

	// leaving is for when the person goes elsewhere. The page asks nothing more, and what it
	// is writing still has the time to arrive before close.
	leaving() {
		if ( !this.current ) return;
		this.current.isLeaving = true;
		SharingPanel.close();
		Uses.end();
		Ask.drop( this.current );
	},

	close() {
		this.current = null;
		Uses.end();
		Live.end();
		Past.showLine();
		Shortcuts.close();
		SharingPanel.close();
		Pass.release();
		Waiting.show();
		Bar.isAway = false;
		Frame.close();
		Ask.close();
	},

	// answer gives the envelope for a request of the page. `tell` is for how far it is, and
	// `signal` ends one that goes on until then.
	async answer( page , message , tell , signal ) {
		const { verb , input = {} } = message;
		if ( verb === "page.go" ) return this.go( page , input );
		if ( !this.verbs.has( verb ) ) return Transport.failed( 403 , "not_allowed" , "A page cannot use this verb." );
		const refused = Visits.refuse( page , verb ) ?? Past.refuse( page , verb ) ?? Waiting.refuse( verb );
		if ( refused ) return refused;
		if ( page.waiting >= this.mostWaiting ) {
			return Transport.failed( 429 , "too_many_requests" , "Too many requests of this page are waiting." , { retry_after: 1 } );
		}
		const answer = await Sides.answer( page , message , tell , signal ) ?? await this.give( page , message , tell , signal );
		if ( verb === "docs.get" && answer.error?.code === "not_found" ) Asking.offer( page , input?.id );
		return answer;
	},

	// give is that for the instance that a page, or a side of it, is in.
	async give( page , message , tell , signal ) {
		const { verb , idempotency_key } = message;
		let { input = {} } = message;
		page.waiting++;
		const act = this.actOf( page , message );
		const isOf = ( kind ) => verb.startsWith( `${kind}.` );
		const isDone = ( envelope ) => {
			if ( Object.hasOwn( Sharing.DOCS , verb ) ) return envelope;
			if ( !envelope.error && Undo.isStep( verb , input ) ) Undo.note( page , act.part_of ?? act.action_id , [ act.action_id ] , !Docs.CALLS.has( verb ) );
			return envelope;
		};
		if ( isOf( "docs" ) && typeof input?.collection === "string" ) page.reads?.add( input.collection );
		if ( verb === "lambdas.start" && input?.later === true ) {
			try { return await Waiting.answer( page , { input , ...act } ); } finally { page.waiting--; }
		}
		if ( isOf( "docs" ) || Docs.CALLS.has( verb ) && ( input?.docs ?? input?.into ?? null ) !== null ) {
			try {
				return isDone( await Docs.answer( page , { verb , input , idempotency_key , ...act , ...this.savingOf( message ) } ) );
			} finally { page.waiting--; }
		}
		if ( Object.hasOwn( Sharing.OTHERS , verb ) ) {
			try { return await Sharing.answer( page , { verb , input } , act ); } finally { page.waiting--; }
		}
		if ( Object.hasOwn( Links.VERBS , verb ) ) {
			try { return await Links.answer( page , { verb , input , idempotency_key } , act ); } finally { page.waiting--; }
		}
		if ( Object.hasOwn( Live.VERBS , verb ) ) {
			try { return await Live.answer( page , { verb , input } ); } finally { page.waiting--; }
		}
		if ( Uses.has( verb ) ) {
			try { return await Uses.answer( page , { verb , input , act } , tell , signal ); } finally { page.waiting--; }
		}
		if ( isOf( "page" ) ) {
			try { return await Dialogs.answer( page , { verb , input } , signal ); } finally { page.waiting--; }
		}
		if ( isOf( "files" ) ) {
			try { return isDone( await Files.answer( page , { verb , input , ...act } , tell , signal ) ); } finally { page.waiting--; }
		}
		if ( Services.VERBS.has( verb ) ) {
			try { return await Services.answer( page , { verb , input } ); } finally { page.waiting--; }
		}
		if ( verb === "lambdas.follow" ) {
			try { return await Jobs.follow( page , input ?? {} , tell , signal ); } finally { page.waiting--; }
		}
		if ( verb === "lambdas.result" ) {
			try { return await Jobs.result( page , { verb , input } ); } finally { page.waiting--; }
		}
		if ( verb === "notices.send" ) input = this.noticeOf( input );
		if ( verb === "logs.write" ) input = await this.reportOf( page , input );
		try { return isDone( await this.send( page , { verb , input , idempotency_key , ...Undo.isStep( verb , input ) && act } ) ); } finally { page.waiting--; }
	},

	// actOf gives what a request says about the action that it belongs to.
	actOf( page , { action_id , part_of , label } ) {
		const text = typeof label === "string" ? [ ...label.trim() ].slice( 0 , this.LONGEST_LABEL ).join( "" ) : "";
		return { action_id: typeof action_id === "string" ? action_id : Transport.newId() , part_of: part_of ?? undefined , view: this.addressOf( page ) , label: text || undefined };
	},

	// savingOf gives how a page wants its change to be saved while the host is away.
	savingOf( { waits , clash } ) {
		return { ...waits === false && { waits } , ...[ "ask" , "last" , "first" ].includes( clash ) && { clash } };
	},

	// noticeOf puts the plain text in the place of the real one. The host reads what it brings, so
	// the real one goes only if the person said that apps may name what is in their docs.
	noticeOf( input ) {
		if ( typeof input?.plain !== "string" ) return input;
		const { plain , ...rest } = input;
		return Bell.tellsNames ? rest : { ...rest , text: plain };
	},

	// addressOf is where a page is in its app. A page that no frame shows is nowhere.
	addressOf( page ) {
		return page.view === undefined || page.isApart ? "" : page.start.slice( page.base.length ) + page.view;
	},

	// isAllPlain says whether the host can read everything that a page uses.
	async isAllPlain( page ) {
		const isPlain = await Promise.all( page.collections.map( ( collection ) => Docs.isPlain( page , collection ) ) ).catch( () => [ false ] );
		return isPlain.every( Boolean );
	},

	// reportOf gives a line for the log. The message of an error that nothing caught can hold
	// something of a doc, so it stays here if the page uses docs that the host cannot read.
	async reportOf( page , input ) {
		if ( input?.uncaught !== true ) return input;
		const { uncaught , ...line } = input;
		return await this.isAllPlain( page ) ? line : { ...line , message: "An error in the page." };
	},

	async send( page , request , beside ) {
		// What a page calls something can say what is in a doc.
		if ( request.label !== undefined && !await this.isAllPlain( page ) ) request = { ...request , label: undefined };
		if ( !page.key ) {
			const problem = await this.renew( page , null );
			if ( problem ) return problem;
		}
		// The key still works for a while, so nothing has to wait for the next one.
		if ( Date.now() >= page.renewAt ) this.renew( page , page.key );
		const key = page.key;
		const envelope = await Transport.ask( { ...request , key } , beside );
		// A lambda can give this code too, and must not run a second time for it.
		if ( envelope.error?.code !== "key_expired" || envelope.error.source !== "host" ) return envelope;
		// The host did nothing yet, so the same request can go again.
		const problem = await this.renew( page , key );
		return problem ?? Transport.ask( { ...request , key: page.key } , beside );
	},

	// renew replaces a key, once for everyone who asks at the same time. It gives
	// the envelope of what went wrong, if something did.
	renew( page , old ) {
		if ( page.key !== old ) return null;
		page.renewing ??= this.getKey( page ).finally( () => { page.renewing = null; } );
		return page.renewing;
	},

	async getKey( page ) {
		if ( page.askKey ) {
			try { this.takeKey( page , await page.askKey() ); } catch ( error ) {
				if ( !( error instanceof HostError ) ) throw error;
				return Transport.failed( error.status , error.code , error.message , { source: error.source , details: error.details } );
			}
			return null;
		}
		const envelope = await this.ask( page.start || "/" , page.me.id );
		// The account cannot open it any more, and another one is not what the page is for.
		const isOther = !envelope.error && envelope.result.me?.id !== page.me.id;
		if ( page.isApart && isOther ) return Transport.failed( 401 , "key_expired" , "This page is not open any more." );
		if ( page.isApart ) {
			if ( envelope.error ) return envelope;
			this.takeKey( page , envelope.result );
			Sides.take( page , envelope.result.sides );
			return null;
		}
		if ( page !== this.current ) return Transport.failed( 401 , "key_expired" , "This page is not open any more." );
		if ( envelope.error ) {
			if ( Shell.isRefusal( envelope.error.code ) ) Shell.open();
			return envelope;
		}
		if ( isOther || envelope.result.piece !== page.piece ) {
			// The app has another page at this address now.
			Shell.open();
			return Transport.failed( 401 , "key_expired" , "This page is not open any more." );
		}
		this.takeKey( page , envelope.result );
		Sides.take( page , envelope.result.sides );
		SavedPages.keep( envelope.result );
		if ( page.keptHere ) {
			// When it is loaded again, the host gives it.
			Frame.source = this.addressOfFiles( envelope.result );
			Object.assign( page , { keptHere: null , files: envelope.result.files } );
		}
		// Another device may have changed the colors or the keys.
		Themes.take( envelope.result.look );
		Shortcuts.take( envelope.result.look );
		Frame.tell( { event: "shortcuts" , ...Shortcuts.forPage() } );
		return null;
	},

	takeKey( page , { key , key_ends , collections , lambdas } ) {
		page.key = key;
		Object.assign( page , { collections: Picks.hold( page , collections ) , lambdas } );
		page.renewAt = Date.parse( key_ends ) - this.renewBefore;
		// On a device whose clock is wrong this would be all the time. The host says
		// when a key has ended, and that is enough.
		if ( page.renewAt <= Date.now() ) page.renewAt = Infinity;
	},

	// go changes the address to another view of the page.
	go( page , input ) {
		const turn = this.going.then( () => this.change( page , input ) );
		this.going = turn.catch( () => {} );
		return turn;
	},

	async change( page , input ) {
		const refuse = ( message ) => Transport.failed( 400 , "bad_input" , message , { details: { field: "view" } } );
		if ( page !== this.current ) return refuse( "This page is not open any more." );
		if ( !this.isView( input?.view ) ) return refuse( "A view starts with a / and has only letters, digits and signs that need no % in an address." );
		const path = this.pathOf( page , input.view );
		const view = this.viewAt( page , path );
		if ( view === null ) return refuse( "This address belongs to another page." );
		// Each step knows the address it came from.
		const from = Visits.path();
		if ( input.back === true && path !== from && history.state?.before === path ) {
			await this.goBack();
			if ( page !== this.current ) return refuse( "This page is not open any more." );
		}
		if ( path !== Visits.path() ) {
			try {
				if ( input.replace === true || input.back === true ) history.replaceState( history.state , "" , Visits.whole( path ) );
				else history.pushState( { before: from } , "" , Visits.whole( path ) );
			} catch {
				// Browsers allow only so many in a short time.
				return Transport.failed( 429 , "too_many_requests" , "The view changed too often." , { retry_after: 10 } );
			}
		}
		// A question was about the view that is left.
		if ( view !== page.view ) Ask.drop( page );
		page.view = view;
		return { status: 200 , request_id: Transport.newId() , result: { view } };
	},

	// moveOn leads the page to another of its views, as a new step.
	moveOn( page , path ) {
		const view = this.viewAt( page , path );
		if ( view === null || path === location.pathname ) return;
		history.pushState( { before: location.pathname } , "" , path );
		Ask.drop( page );
		page.view = view;
		Frame.tell( { event: "view" , view } );
	},

	// goBack goes one step back and waits until the browser is there.
	goBack() {
		this.isGoingBack = true;
		return new Promise( ( resolve ) => {
			const finish = () => {
				clearTimeout( timer );
				removeEventListener( "popstate" , finish );
				this.isGoingBack = false;
				resolve();
			};
			// The step can be one inside the frame, and then nothing is heard here.
			const timer = setTimeout( finish , 1000 );
			addEventListener( "popstate" , finish );
			history.back();
		});
	},

	// isView takes only what every browser leaves as it is in an address, so that
	// the host reads the same view again after a reload.
	isView( view ) {
		return typeof view === "string"
			&& view.length <= 2000
			&& /^\/[A-Za-z0-9\-._~!$&'()*+,;=:@/]*$/.test( view )
			&& !view.includes( "//" )
			&& !Visits.is( view )
			&& !view.split( "/" ).some( ( part ) => part === "." || part === ".." );
	},

	pathOf( page , view ) {
		return ( page.start + view ).replace( /\/$/ , "" ) || "/";
	},

	// viewAt gives the view that an address is of this page, or null if the host
	// would open something else there.
	viewAt( page , path ) {
		path = path.replace( /\/$/ , "" );
		const isAt = ( path , start ) => path === start || path.startsWith( start + "/" );
		if ( !isAt( path , page.start ) || isAt( path , "/_host" ) ) return null;
		const rest = path.slice( page.base.length );
		// Right after the slug, or first at an app's own address, an instance is named.
		if ( rest.startsWith( "/~" ) && !page.base.includes( "/~" ) ) return null;
		if ( page.pages.some( ( other ) => other.length > page.page.length && isAt( rest , other ) ) ) return null;
		return path.slice( page.start.length ) || "/";
	},

	// moveTo tells the page that back or forward led to another of its views. It
	// gives false if the address is not one of them.
	moveTo( path ) {
		// The page asked for this step itself.
		if ( this.isGoingBack ) return true;
		const page = this.current;
		const view = page && this.viewAt( page , path );
		if ( !view ) return false;
		if ( view !== page.view ) {
			Ask.drop( page );
			page.view = view;
			Frame.tell( { event: "view" , view } );
		}
		return true;
	},
};
