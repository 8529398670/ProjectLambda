// The library for pages. It makes one global, host. A page has no key and no
// address to send to: everything goes through one private channel to the shell
// around it, which answers.
const host = ( () => {
	/* strokes.js */

	class HostError extends Error {
		constructor( { status , error } ) {
			super( error.message );
			this.name = "HostError";
			this.status = status;
			this.code = error.code;
			this.source = error.source;
			this.details = error.details ?? {};
			this.retryAfter = error.retry_after ?? 0;
			// An answer that got lost can be one of a change that was made.
			this.canRepeat = error.can_repeat ?? true;
		}
	}

	// How long a request that could work a moment later is sent again, in milliseconds. One
	// whose first try still runs can take as long as the longest call.
	const TRY_FOR = 30_000;
	const RUNS_FOR = 110_000;

	// The same while the host is updated, and the longest wait between two tries then.
	const UPDATES_FOR = 180_000;
	const UPDATES_WAIT = 3000;

	// How many errors one page reports. More of them say nothing new.
	const MOST_REPORTS = 20;

	// The smaller copies of a picture, by the pixels on their longest side. The larger one is
	// made first, and the other one from it.
	const COPIES = [ [ "medium" , 2048 ] , [ "small" , 512 ] ];
	const QUALITY = 0.82;

	// The same change of the same fields again, this soon after the last one, is a part of the
	// same action for as long as FOR, in milliseconds.
	const JOINED = new Set( [ "docs.set" , "docs.replace" , "docs.add_to_number" ] );
	const JOINED_WITHIN = 2000;
	const JOINED_FOR = 5 * 60 * 1000;

	// For how long a page that was loaded again looks for the place where it was.
	const PUT_BACK_FOR = 3000;
	// How often in a row all of it has to be there.
	const STILL = 10;

	// How many pairs of words are compared when two texts are put together.
	const MOST_COMPARED = 4_000_000;

	const waiting = new Map();
	const listeners = { leave: new Set() , view: new Set() , theme: new Set() , change: new Set() , online: new Set() , access: new Set() };
	// What the page watches, and the docs and groups that it listens to.
	const watches = new Set();
	const channels = new Set();
	// Who was there the last time, by the ID of the doc or group.
	const present = new Map();
	// How long to wait between two messages, in milliseconds.
	const BETWEEN = 55;
	// What was done on the screen only, by its ID, and how it is undone and done again.
	const steps = new Map();
	// What group runs right now, and the last change that others can join.
	let grouped = null;
	let lastWaiting = 0;
	let last = null;
	let port = null;
	let texts = {};
	// The few words of the host itself, for its ready-made pieces.
	let words = {};
	// The shortcuts of this page by their ID, and those of the host, each with its keys.
	const shortcuts = new Map();
	let hostKeys = [];
	// Whether the page said that it has something that is not saved.
	let hasUnsaved = false;
	let lastId = 0;
	let finishStart;

	// crypto.randomUUID is missing on a plain HTTP address.
	function newId() {
		const bytes = crypto.getRandomValues( new Uint8Array( 16 ) );
		bytes[ 6 ] = bytes[ 6 ] & 0x0f | 0x40;
		bytes[ 8 ] = bytes[ 8 ] & 0x3f | 0x80;
		const hex = Array.from( bytes , ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
		return hex.replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
	}

	// Only the first start message of the shell counts.
	function hear( event ) {
		if ( port || event.source !== window.top || event.data?.host !== "start" || !event.ports[ 0 ] ) return;
		removeEventListener( "message" , hear );
		const { view , text , me , app , instance , link , theme , place , found , isOnline } = event.data;
		( { text: texts , words , shortcuts: hostKeys } = event.data );
		Object.assign( library , { view , me , app , instance , link: link ?? null , found: found ?? null , isOnline: isOnline ?? true } );
		port = event.ports[ 0 ];
		port.onmessage = ( { data } ) => take( data );
		draw( theme );
		// The shell covers the page until the first picture with its colors.
		requestAnimationFrame( () => requestAnimationFrame( () => port.postMessage( { drawn: true } ) ) );
		fillAll();
		finishStart();
		if ( place ) putBack( place );
	}

	// The shell tells these by itself. Everything else it sends is an answer.
	const EVENTS = {
		view( { view } ) {
			library.view = view;
			tell( "view" , view );
		},
		theme( { theme } ) {
			draw( theme );
			tell( "theme" , library.theme );
		},
		// Someone pressed the keys of a shortcut of this page in the bar.
		shortcut: ( { id } ) => { shortcuts.get( id )?.run(); },
		// Something was undone or done again, or somebody else changed it. The page is loaded anew
		// after an undo if it does not listen.
		changed( { docs , isFromOthers = false } ) {
			if ( !isFromOthers ) last = null;
			tell( "change" , docs );
		},
		// Docs of a collection can be other ones now.
		fresh( { collection , ids , all } ) {
			for ( const one of watches ) if ( one.collection === collection && ( all || one.id === null || ids.includes( one.id ) ) ) one.look();
		},
		// Somebody else can be on the lists of a collection now.
		access: ( { collection } ) => tell( "access" , collection ),
		// Whether the host can be reached, and how many changes wait for it or need an answer.
		online( { isOnline , waiting } ) {
			if ( library.isOnline === isOnline && lastWaiting === waiting ) return;
			// What was read while the host was away can be old, and nothing else says so.
			if ( isOnline && !library.isOnline ) for ( const one of watches ) one.look();
			library.isOnline = isOnline;
			lastWaiting = waiting;
			tell( "online" , { isOnline , waiting } );
		},
		message( { place , kind , data , by , from } ) {
			for ( const one of channels ) if ( one.place === place ) one.hear( kind , data , { by , from } );
		},
		here( { place , people } ) {
			present.set( place , people );
			for ( const one of channels ) if ( one.place === place ) one.show?.( people );
		},
		left( { place } ) {
			for ( const one of channels ) if ( one.place === place ) one.end();
		},
		missed() {
			for ( const one of channels ) one.miss?.();
		},
		leave() {
			port.postMessage( { place: placeNow() } );
		},
		// The person goes elsewhere, and the shell waits a moment for what is not saved.
		save: () => tell( "leave" ),
		step( { id , direction } ) {
			try { steps.get( id )?.[ direction ]?.(); } catch ( error ) { reportError( error ); }
		},
		// Other keys were chosen for some.
		shortcuts( { host , page } ) {
			hostKeys = host;
			for ( const { id , keys } of page ) if ( shortcuts.has( id ) ) shortcuts.get( id ).keys = keys;
		},
	};

	function tell( event , about ) {
		for ( const listener of listeners[ event ] ) {
			// One that fails does not keep the others from hearing it.
			try { listener( about ); } catch ( error ) { reportError( error ); }
		}
	}

	// pathTo gives a selector for an element that is most likely the same one after the page was
	// loaded again.
	function pathTo( element ) {
		if ( element.id ) return `#${CSS.escape( element.id )}`;
		const above = element.parentElement;
		return above ? `${pathTo( above )} > :nth-child( ${[ ...above.children ].indexOf( element ) + 1} )` : ":root";
	}

	// placeNow says where the page is scrolled to, also inside of it, and what has the focus.
	function placeNow() {
		const root = document.scrollingElement;
		const inside = [ ...document.querySelectorAll( "body *" ) ].filter( ( element ) => element.scrollTop > 0 || element.scrollLeft > 0 );
		const focused = document.activeElement;
		return {
			scrolls: [ root , ...inside ].filter( Boolean ).map( ( element ) => [ pathTo( element ) , element.scrollLeft , element.scrollTop ] ),
			focus: focused && focused !== document.body ? pathTo( focused ) : null,
		};
	}

	// putBack goes there again. What the page draws comes bit by bit, and what comes late moves the
	// rest, so this goes on until all of it has been in its place for a while or someone does
	// something.
	function putBack( { scrolls , focus } ) {
		const end = Date.now() + PUT_BACK_FOR;
		let still = 0;
		const signs = [ "pointerdown" , "wheel" , "touchstart" , "keydown" ];
		const stop = () => {
			clearInterval( timer );
			for ( const sign of signs ) removeEventListener( sign , stop , true );
		};
		const go = () => {
			const moved = scrolls.filter( ( [ path , left , top ] ) => {
				const element = document.querySelector( path );
				const isThere = element && Math.abs( element.scrollTop - top ) <= 1 && Math.abs( element.scrollLeft - left ) <= 1;
				if ( !isThere ) element?.scrollTo( { left , top , behavior: "instant" } );
				return !isThere;
			});
			const element = focus && document.querySelector( focus );
			// The page may have put it somewhere by itself.
			if ( element && document.activeElement !== element ) element.focus( { preventScroll: true } );
			if ( element && document.activeElement === element ) focus = null;
			still = moved.length === 0 && !focus ? still + 1 : 0;
			if ( still >= STILL || Date.now() > end ) stop();
		};
		const timer = setInterval( go , 50 );
		for ( const sign of signs ) addEventListener( sign , stop , true );
		go();
	}

	// draw puts the colors into the page as CSS variables, also for one without the stylesheet.
	function draw( theme ) {
		library.theme = theme;
		const root = document.documentElement;
		// The browser's own fields, and the text of a page without the stylesheet, go by this.
		root.style.colorScheme = theme.mode;
		if ( theme.mode === "dark" ) root.dataset.bsTheme = "dark"; else delete root.dataset.bsTheme;
		for ( const [ name , color ] of Object.entries( theme.colors ) ) root.style.setProperty( `--host-${name.replaceAll( "_" , "-" )}` , color );
	}

	// press runs a shortcut of the page here. Of one of the host, the shell hears only which one
	// it was, and never what else is typed.
	function press( event ) {
		// A dialog has the keys for itself.
		if ( event.defaultPrevented || !port || document.querySelector( "dialog:modal" ) ) return;
		const keys = Strokes.pressed( event );
		if ( !keys || !Strokes.counts( keys , event.target ) ) return;
		const own = [ ...shortcuts.values() ].find( ( shortcut ) => shortcut.keys.includes( keys ) );
		const ofHost = hostKeys.find( ( shortcut ) => shortcut.keys.includes( keys ) );
		if ( !own && !ofHost ) return;
		event.preventDefault();
		if ( own ) own.run( event ); else port.postMessage( { shortcut: ofHost.id } );
	}

	function take( message ) {
		if ( Object.hasOwn( EVENTS , message.event ?? "" ) ) return EVENTS[ message.event ]( message );
		const one = waiting.get( message.id );
		if ( !one ) return;
		if ( message.progress ) {
			try { one.tell?.( message.progress ); } catch ( error ) { reportError( error ); }
			return;
		}
		waiting.delete( message.id );
		if ( message.error ) one.reject( new HostError( message ) );
		else one.resolve( "job" in message ? { job: message.job } : message.result );
	}

	// isPassing says whether the same request can work a moment later.
	function isPassing( { status , code , source , canRepeat } ) {
		if ( source === "browser" ) return code === "unreachable" && canRepeat;
		return source === "host" && ( status === 429 || status === 503 || code === "still_running" );
	}

	// isUpdating says whether another version of the host seems to be starting. Before it answers,
	// what is in between does, and says that there is nobody.
	const isUpdating = ( { status , code , source } ) => source === "browser" ? code === "unreachable" && ( status === 502 || status === 503 ) : code === "updating" && source === "host";

	// actionOf says which action a change belongs to, if that is not one of its own.
	function actionOf( verb , input , action ) {
		if ( grouped ) return { part_of: grouped.id , label: grouped.label };
		if ( !JOINED.has( verb ) ) {
			if ( /^(?:docs|files)\./.test( verb ) && !/\.(?:get|list|query|trash|copies)$/.test( verb ) ) last = null;
			return {};
		}
		const what = JSON.stringify( [ verb , input?.collection , input?.id , input?.field ?? Object.keys( input?.fields ?? {} ) ].map( String ) );
		const now = Date.now();
		if ( last?.what === what && now - last.at < JOINED_WITHIN && now - last.first < JOINED_FOR ) {
			last.at = now;
			return { part_of: last.id };
		}
		last = { what , id: action , first: now , at: now };
		return {};
	}

	// send goes again after what passes. The key says that it is the same request, so the
	// host makes no change twice.
	async function send( verb , input = {} , tell = null , signal = null ) {
		const action_id = newId();
		const { waits , clash , ...rest } = input;
		// How a change is saved is for the shell, and no part of what the host gets.
		const isChange = verb.startsWith( "docs." );
		const request = { verb , input: isChange ? rest : input , action_id , idempotency_key: newId() , ...actionOf( verb , input , action_id ) , ...isChange && { waits , clash } };
		const start = Date.now();
		for ( let tried = 0; ; tried++ ) {
			try {
				return await sendOnce( request , tell , signal );
			} catch ( error ) {
				const wait = Math.max( error.retryAfter * 1000 , Math.min( 500 * 2 ** tried , isUpdating( error ) ? UPDATES_WAIT : 8000 ) * ( 0.75 + Math.random() / 2 ) );
				const end = start + ( error.code === "still_running" ? RUNS_FOR : isUpdating( error ) ? UPDATES_FOR : TRY_FOR );
				if ( !( error instanceof HostError ) || !isPassing( error ) || Date.now() + wait > end || signal?.aborted ) throw error;
				await new Promise( ( resolve ) => { setTimeout( resolve , wait ); } );
			}
		}
	}

	async function sendOnce( request , tell , signal ) {
		await library.ready;
		const id = ++lastId;
		return new Promise( ( resolve , reject ) => {
			try {
				port.postMessage( { ...request , id } );
			} catch {
				const error = { code: "bad_request" , message: "This cannot be written as JSON." , source: "browser" };
				return reject( new HostError( { status: 400 , error } ) );
			}
			waiting.set( id , { resolve , reject , tell } );
			signal?.addEventListener( "abort" , () => port.postMessage( { stop: id } ) );
		});
	}

	// follow gives what happens in a job, until it has ended or nobody asks for more. It goes on
	// after a break, also of the network.
	async function* follow( id , { after } = {} ) {
		const events = [];
		const stop = new AbortController();
		let wake = () => {};
		let isDone = false;
		let failed = null;
		const hear = ( event ) => { events.push( event ); wake(); };
		send( "lambdas.follow" , { id , after } , hear , stop.signal ).catch( ( error ) => { failed = error; } ).finally( () => { isDone = true; wake(); } );
		try {
			for ( ;; ) {
				while ( events.length > 0 ) yield events.shift();
				if ( failed ) throw failed;
				if ( isDone ) return;
				await new Promise( ( resolve ) => { wake = resolve; } );
			}
		} finally {
			if ( !isDone ) stop.abort();
		}
	}

	// same gives for each part of one list the place of the same part in another, or -1. The pairs
	// are in order, and as many as there can be.
	function same( one , other ) {
		const rows = Array.from( { length: one.length + 1 } , () => new Uint32Array( other.length + 1 ) );
		for ( let a = one.length - 1; a >= 0; a-- ) {
			for ( let b = other.length - 1; b >= 0; b-- ) rows[ a ][ b ] = one[ a ] === other[ b ] ? rows[ a + 1 ][ b + 1 ] + 1 : Math.max( rows[ a + 1 ][ b ] , rows[ a ][ b + 1 ] );
		}
		const places = new Array( one.length ).fill( -1 );
		for ( let a = 0 , b = 0; a < one.length && b < other.length; ) {
			if ( one[ a ] === other[ b ] ) places[ a++ ] = b++;
			else if ( rows[ a + 1 ][ b ] >= rows[ a ][ b + 1 ] ) a++;
			else b++;
		}
		// A space alone is no sign that it is the same place.
		return places.map( ( place , at ) => one[ at ].trim() === "" && ( places[ at - 1 ] ?? -1 ) === -1 && ( places[ at + 1 ] ?? -1 ) === -1 ? -1 : place );
	}

	// both puts two texts for one place together, and leaves nothing of them out.
	function both( before , mine , theirs ) {
		if ( mine === before || mine === theirs ) return theirs;
		if ( theirs === before ) return mine;
		if ( mine.startsWith( before ) && theirs.startsWith( before ) ) {
			// Whoever went on with a word goes first, so that it stays one word.
			const [ own , other ] = [ mine , theirs ].map( ( text ) => text.slice( before.length ) );
			if ( /^\S/.test( own ) && /^\s/.test( other ) ) return mine + other;
			if ( /^\s/.test( own ) ) return theirs + own;
		}
		const join = ( one , other ) => one + ( one === "" || other === "" || /\s$/.test( one ) || /^\s/.test( other ) ? "" : " " ) + other;
		// One went on with what the other one replaced.
		if ( mine.startsWith( before ) ) return join( theirs , mine.slice( before.length ) );
		if ( theirs.startsWith( before ) ) return join( mine , theirs.slice( before.length ) );
		return join( theirs , mine );
	}

	function mergeText( before , mine , theirs ) {
		if ( mine === before || mine === theirs || theirs === before ) return both( before , mine , theirs );
		// By words, or by lines if there are too many words to compare.
		let parts = [];
		for ( const by of [ /(\s+)/ , /(\n)/ ] ) {
			parts = [ before , mine , theirs ].map( ( text ) => text.split( by ).filter( ( part ) => part !== "" ) );
			if ( parts[ 0 ].length * Math.max( parts[ 1 ].length , parts[ 2 ].length ) <= MOST_COMPARED ) break;
		}
		const [ old , own , other ] = parts;
		if ( old.length * Math.max( own.length , other.length ) > MOST_COMPARED ) return both( before , mine , theirs );
		const [ inOwn , inOther ] = [ same( old , own ) , same( old , other ) ];
		let [ text , a , b , c ] = [ "" , 0 , 0 , 0 ];
		// What all three have stays, and what is between is put together piece by piece.
		for ( let at = 0; at <= old.length; at++ ) {
			if ( at < old.length && ( inOwn[ at ] === -1 || inOther[ at ] === -1 ) ) continue;
			const [ ownEnd , otherEnd ] = at < old.length ? [ inOwn[ at ] , inOther[ at ] ] : [ own.length , other.length ];
			text += both( old.slice( a , at ).join( "" ) , own.slice( b , ownEnd ).join( "" ) , other.slice( c , otherEnd ).join( "" ) );
			if ( at < old.length ) text += old[ at ];
			[ a , b , c ] = [ at + 1 , ownEnd + 1 , otherEnd + 1 ];
		}
		return text;
	}

	// watch gives what a read has now, and again each time that this is something else.
	function watch( collection , what , work ) {
		const id = typeof what === "string" ? what : null;
		const read = () => id === null ? send( "docs.query" , { ...what , collection } ) : send( "docs.get" , { collection , id } ).catch( ( error ) => {
			if ( error.code !== "not_found" ) throw error;
			return null;
		});
		let [ shown , isBusy , isBehind , isOver ] = [ undefined , false , false , false ];
		const look = async () => {
			isBehind = true;
			if ( isBusy ) return;
			isBusy = true;
			while ( isBehind && !isOver ) {
				isBehind = false;
				try {
					const found = await read();
					const text = JSON.stringify( found );
					if ( isOver || text === shown ) continue;
					shown = text;
					work( found );
				} catch ( error ) {
					reportError( error );
				}
			}
			isBusy = false;
		};
		const one = { collection , id , look };
		watches.add( one );
		if ( watches.size === 1 ) send( "page.listen" , { watches: true } ).catch( reportError );
		look();
		return () => {
			isOver = true;
			if ( watches.delete( one ) && watches.size === 0 ) send( "page.listen" , { watches: false } ).catch( reportError );
		};
	}

	// taken is what came out of a recording: the file, what is known of it, or null if it was closed.
	const taken = ( { file , is_closed , ...known } ) => is_closed ? null : file ?? known;

	// enter begins to listen to a doc or a group. It gives a function that ends that.
	function enter( { collection , id , group } , one , here = false ) {
		const place = send( "channels.open" , { ...group ? { group } : { collection , id } , here } ).then( ( { place , people } ) => {
			one.place = place;
			// Who is there can have come before the answer.
			const known = present.get( place ) ?? people;
			if ( known ) one.show?.( known );
			return place;
		});
		channels.add( one );
		place.catch( () => channels.delete( one ) );
		one.close = async () => {
			if ( !channels.delete( one ) ) return;
			await send( "channels.close" , { place: await place , here } );
		};
		return place;
	}

	function channel( where , { missed , ended } = {} ) {
		const kinds = new Map();
		const waits = new Map();
		let sending = null;
		const one = {
			hear( kind , data , about ) {
				for ( const work of kinds.get( kind ) ?? [] ) try { work( data , about ); } catch ( error ) { reportError( error ); }
			},
			miss: () => missed?.(),
			end() {
				channels.delete( one );
				ended?.();
			},
		};
		const opened = enter( where , one );
		opened.catch( reportError );
		const sendAll = async () => {
			try {
				const place = await opened;
				while ( waits.size > 0 ) {
					const [ [ kind , data ] ] = waits;
					waits.delete( kind );
					if ( !channels.has( one ) ) return;
					await send( "channels.send" , { place , kind , data } );
					await new Promise( ( resolve ) => { setTimeout( resolve , BETWEEN ); } );
				}
			} finally {
				sending = null;
			}
		};
		return {
			send( kind , data = null ) {
				waits.set( kind , data );
				return sending ??= sendAll();
			},
			on( kind , work ) {
				if ( !kinds.has( kind ) ) kinds.set( kind , new Set() );
				kinds.get( kind ).add( work );
				return () => kinds.get( kind ).delete( work );
			},
			close: () => one.close(),
		};
	}

	function here( where , work ) {
		const one = { hear() {} , show: work , end: () => { channels.delete( one ); work( [] ); } };
		enter( where , one , true ).catch( reportError );
		return () => { one.close().catch( reportError ); };
	}

	const start = async ( lambda , input = {} , { docs , into , about , callback , later = false } = {} ) => ( await send( "lambdas.start" , { lambda , input , ...docs && { docs } , ...into && { into } , ...about && { about } , ...callback && { callback } , ...later && { later } } ) ).job ?? null;

	// smallCopies makes the smaller ones of a picture, the right way up. There are none of
	// what this browser cannot draw, and none that would not be smaller.
	async function smallCopies( file ) {
		// An SVG has no size of its own, and is small.
		if ( !/^image\/(?!svg)/.test( file.type ) ) return {};
		const copies = {};
		let from = null;
		try {
			from = await createImageBitmap( file , { imageOrientation: "from-image" } );
			for ( const [ name , most ] of COPIES ) {
				const by = most / Math.max( from.width , from.height );
				if ( by >= 1 ) continue;
				const canvas = document.createElement( "canvas" );
				[ canvas.width , canvas.height ] = [ from.width , from.height ].map( ( side ) => Math.max( 1 , Math.round( side * by ) ) );
				const context = canvas.getContext( "2d" );
				context.imageSmoothingQuality = "high";
				context.drawImage( from , 0 , 0 , canvas.width , canvas.height );
				const copy = await write( canvas , file.type );
				if ( copy && copy.size < file.size ) copies[ name ] = copy;
				from.close?.();
				from = canvas;
			}
		} catch {
			// The original is there for whoever wants a small one.
		}
		from?.close?.();
		return copies;
	}

	// write gives the picture on a canvas as WebP. Safari cannot write that, and gives a PNG.
	// That is large for a photo, and a JPEG has nothing to see through, so it depends on what
	// the picture was.
	async function write( canvas , type ) {
		const as = ( type ) => new Promise( ( resolve ) => { canvas.toBlob( resolve , type , QUALITY ); } );
		const copy = await as( "image/webp" );
		return copy?.type !== "image/webp" && /^image\/(jpe?g|hei[cf])$/.test( type ) ? as( "image/jpeg" ) : copy;
	}

	// report tells the host about an error that nothing in the page caught. The shell leaves
	// the message out where it could have something of an end-to-end doc in it. Safari says
	// nothing about an error that a script of a page throws, only about a rejected promise.
	let reports = 0;
	function report( error , { filename = "" , lineno = 0 , colno = 0 , message = "" } = {} ) {
		if ( ++reports > MOST_REPORTS ) return;
		// The address of the page's files is only for this page.
		// One that the browser kept has none, and its scripts are addresses themselves.
		const own = location.protocol === "about:" ? /data:[^\s:)]+/g : new URL( "." , location.href ).href;
		const cut = ( text ) => String( text ).replaceAll( own , "" ).slice( 0 , 4000 );
		const isHidden = !error && message === "Script error.";
		const text = isHidden ? "An error in a script. This browser does not say which." : error?.message ?? ( message || error );
		const input = {
			level: "error",
			message: cut( text ) || "An error without a message.",
			fields: { kind: isHidden ? "unknown" : cut( error?.name ?? typeof error ) , file: cut( filename ) , line: lineno , column: colno },
			uncaught: true,
		};
		send( "logs.write" , input ).catch( () => {} );
	}

	function fillIn( texts , name , values = {} ) {
		const text = Object.hasOwn( texts , name ) ? texts[ name ] : "";
		return text.replace( /\{([a-z_]+)\}/g , ( whole , key ) => values[ key ] ?? whole );
	}

	// fill puts the text into an element that names one. A text that is missing or
	// empty hides its element. What the page has hidden itself stays hidden.
	const emptied = new WeakSet();
	function fill( element ) {
		const text = library.text( element.dataset.i18n );
		if ( element.textContent !== text ) element.textContent = text;
		if ( text === "" && !element.hidden ) {
			element.hidden = true;
			emptied.add( element );
		} else if ( text !== "" && emptied.delete( element ) ) element.hidden = false;
	}

	// fillAll does that for every element there is and every one that comes later.
	function fillAll() {
		const within = ( node ) => {
			if ( node.nodeType === Node.ELEMENT_NODE && node.matches( "[data-i18n]" ) ) fill( node );
			node.querySelectorAll?.( "[data-i18n]" ).forEach( fill );
		};
		within( document );
		new MutationObserver( ( changes ) => {
			for ( const change of changes ) {
				if ( change.type === "childList" ) change.addedNodes.forEach( within );
				else if ( change.target.matches( "[data-i18n]" ) ) fill( change.target );
			}
		}).observe( document , { subtree: true , childList: true , attributeFilter: [ "data-i18n" ] } );
	}

	const library = {
		// From the shell, once ready is done.
		view: "/",
		me: null,
		app: null,
		instance: null,
		// The doc that a search on the home screen led to: its collection and its id, or null.
		found: null,
		// Whether the host can be reached. While it cannot, docs come from this browser: get, list and
		// query then have offline, and complete says whether that is all there is. What is saved waits
		// here, and its result has waiting.
		isOnline: true,
		// The mode, light or dark, and the colors by their names. In CSS they are --host-text,
		// --host-accent-text and so on.
		theme: null,

		ready: new Promise( ( resolve ) => { finishStart = resolve; } ),

		Error: HostError,

		// send uses any verb, for those that have no function here.
		send,

		// options can have base_revision wherever a doc that is there is changed, id in
		// create, and create in set and replace, which makes the doc if there is none. In
		// get and list, fields gives only those fields of each doc. In addToList,
		// skip_present leaves out items that are already there. With delete_at in create and
		// set, a time as a text, the doc deletes itself then, and null takes that back.
		//
		// Every change can have two more. With waits: false it fails with offline if the host cannot
		// be reached, and never waits. clash says what happens if it waited and somebody else changed
		// the same field: ask, last or first, in place of what the collection says.
		docs: {
			get: ( collection , id , options ) => send( "docs.get" , { ...options , collection , ...Array.isArray( id ) ? { ids: id } : { id } } ),
			create: ( collection , data , options ) => send( "docs.create" , { ...options , collection , data } ),
			set: ( collection , id , fields , options ) => send( "docs.set" , { ...options , collection , id , fields } ),
			replace: ( collection , id , data , options ) => send( "docs.replace" , { ...options , collection , id , data } ),
			remove: ( collection , id , fields , options ) => send( "docs.remove" , { ...options , collection , id , fields } ),
			delete: ( collection , id , options ) => send( "docs.delete" , { ...options , collection , id } ),
			addToNumber: ( collection , id , field , by , options ) => send( "docs.add_to_number" , { ...options , collection , id , field , by } ),
			addToList: ( collection , id , field , items , options ) => send( "docs.add_to_list" , { ...options , collection , id , field , items } ),
			removeFromList: ( collection , id , field , items , options ) => send( "docs.remove_from_list" , { ...options , collection , id , field , items } ),
			// query finds docs by what is in them. The answer has items, next, which goes in
			// cursor for the page after it, and count and totals if the query asks for them.
			query: ( collection , query ) => send( "docs.query" , { ...query , collection } ),
			// watch gives a doc, for an ID, or the answer to a query to work, and again each time
			// that anybody changed it. A doc that is not there, or not any more, is null. It gives a
			// function that ends it.
			watch,
			// A deleted doc is in the trash for a while. trash gives those of a collection as they
			// were, each with deleted: { at , by , until }. restore brings one back, and purge
			// deletes it for good. Without an ID, purge empties the trash.
			async trash( collection , options ) {
				const docs = [];
				let cursor;
				do {
					const part = await send( "docs.trash" , { ...options , collection , cursor } );
					docs.push( ...part.items );
					cursor = part.next;
				} while ( cursor );
				return docs;
			},
			// Who has a doc. In create, group puts it under a group, by its ID or its name, others_can
			// says what the others there can do with it, and share is a list as in share.
			// access gives the owner, what this person can do, and the members.
			access: ( collection , id ) => send( "docs.access" , { collection , id } ),
			// share takes a list of { account or group , can , until }, where can is read, add or
			// change, or null for whoever is taken off. A person can have manages too.
			share: ( collection , id , members ) => send( "docs.share" , { collection , id , with: [ members ].flat() } ),
			unshare: ( collection , id , members ) => send( "docs.share" , { collection , id , with: [ members ].flat().map( ( { account , group } ) => ( { account , group , can: null } ) ) } ),
			leave: async ( collection , id ) => { await send( "docs.leave" , { collection , id } ); },
			// give makes somebody else the owner. With keep, this person still has the doc.
			give: async ( collection , id , account , { keep = false } = {} ) => { await send( "docs.give" , { collection , id , account , keep } ); },
			// putInGroup puts docs that are there under a group, as if they had been made in it, 500 at
			// most. Whoever had one in another way has it no more.
			putInGroup: async ( collection , ids , group ) => { await send( "docs.put_in_group" , { collection , ids: [ ids ].flat() , group } ); },
			restore: ( collection , id ) => send( "docs.restore" , { collection , id } ),
			async purge( collection , id ) {
				let more = true;
				while ( more ) ( { more } = await send( "docs.purge" , { collection , ...id === undefined ? { all: true } : { id } } ) );
			},
			// copies gives earlier states of a doc, the newest first, with next, which goes in
			// before for older ones. goBack makes the one with that revision the newest state.
			copies: ( collection , id , options ) => send( "docs.copies" , { ...options , collection , id } ),
			goBack: ( collection , id , revision ) => send( "docs.go_back" , { collection , id , revision } ),
			batch: async ( changes , options ) => ( await send( "docs.batch" , { ...options , changes } ) ).results,

			// list gives every doc of a collection.
			async list( collection , options ) {
				const docs = [];
				let cursor;
				do {
					const part = await send( "docs.list" , { ...options , collection , cursor , limit: 500 } );
					docs.push( ...part.items );
					cursor = part.next;
				} while ( cursor );
				return docs;
			},
		},

		// The files of a doc. A file is a Blob, and never changes. Anything that is known of one
		// has id, name, type, size, collection, doc, created_at and copies, which names the
		// smaller copies that there are.
		files: {
			// put attaches a file to a doc. options can have name, and onProgress, which is called
			// with { sent , size }, and signal, which stops it. After a break, the same file that a
			// person chooses again goes on where it was. Of a picture it makes smaller copies, unless options has copies: an
			// object with small and medium, each a Blob, or an empty one.
			async put( collection , doc , file , { onProgress , signal , name , copies } = {} ) {
				if ( !( file instanceof Blob ) ) throw new TypeError( "A file has to be a File or a Blob." );
				const input = { collection , doc , file , name , copies: copies ?? await smallCopies( file ) };
				signal?.throwIfAborted();
				return send( "files.put" , input , onProgress , signal );
			},
			// get gives what is known of a file, with blob. With size, small or medium, it is that
			// copy. Then copy says which one it is, or is null for the original if there is none.
			get: ( id , { size } = {} ) => send( "files.get" , { file: id , size } ),
			list: async ( collection , doc ) => ( await send( "files.list" , { collection , doc } ) ).items,
			rename: ( id , name ) => send( "files.rename" , { file: id , name } ),
			// delete puts a file into the trash, or with forGood deletes it at once.
			delete: ( id , { forGood = false } = {} ) => send( "files.delete" , { file: id , for_good: forGood } ),
			trash: async ( collection ) => ( await send( "files.trash" , { collection } ) ).items,
			restore: ( id ) => send( "files.restore" , { file: id } ),
			purge: ( id ) => send( "files.purge" , { file: id } ),
		},

		// call runs a lambda. It can open only the docs that options.docs names, unless the
		// host can read them anyway. That is a list of { collection , ids or where , change ,
		// create }: change lets the lambda change those docs, and create lets it add others.
		call: ( lambda , input = {} , { docs , into } = {} ) => send( "lambdas.call" , { lambda , input , ...docs && { docs } , ...into && { into } } ),

		// A job is a call that nobody has to wait for. It goes on when the page is closed, and
		// after the host was stopped. start takes what call does, and gives the job's ID at once.
		// options.about names docs, as a list of { collection , id }, by which jobs finds it again.
		// The ones that options.docs names by their ID are among them anyway. With options.later it
		// waits if the host cannot be reached, and then there is no ID. One with end-to-end docs
		// cannot wait.
		start,
		// follow is for "for await": it gives everything that happens in a job. Each event has a
		// kind: state, progress with done and text, line of the log, chunk with what the lambda
		// sent, or missed if older ones are not kept any more. Its at goes in options.after to go
		// on from there. Leaving the loop ends it.
		follow,
		// stream does both, for a lambda that sends its answer bit by bit.
		stream: async function* ( lambda , input , options ) { yield* follow( await start( lambda , input , options ) ); },
		// job says how a job is, and result waits for what comes out of it, or its error.
		job: ( id ) => send( "lambdas.status" , { id } ),
		async result( id ) {
			for await ( const event of follow( id ) ) if ( [ "finished" , "failed" , "cancelled" ].includes( event.state ) ) break;
			return send( "lambdas.result" , { id } );
		},
		cancel: ( id ) => send( "lambdas.cancel" , { id } ),
		// jobs gives the newest ones first, as items, with next for cursor. options can have doc,
		// as { collection , id }, and limit.
		jobs: ( options = {} ) => send( "lambdas.jobs" , options ),
		jobLog: async ( id ) => ( await send( "lambdas.log" , { id } ) ).lines,

		// Schedules run a lambda while nobody is there: at a time with cron or at, or with changes when
		// a doc of a collection was changed. There is one of each name, and saving it again changes it.
		// save takes { name , lambda , input , cron or at or changes , zone , collections , label }.
		// collections says what it can read or change, and without it that is what the lambda lists. It
		// opens no end-to-end docs. An at without Z, such as 2027-01-31T09:00, is on the clock in zone.
		// With undo: false, in save and delete, it is no step of its own, for one that the page keeps in
		// line with a doc. list has when each runs next, and why one is paused.
		schedules: {
			save: ( schedule ) => send( "schedules.save" , schedule ),
			list: ( options = {} ) => send( "schedules.list" , options ),
			run: async ( id ) => ( await send( "schedules.run" , { id } ) ).job,
			pause: ( id ) => send( "schedules.pause" , { id } ),
			resume: ( id ) => send( "schedules.resume" , { id } ),
			delete: ( id , options = {} ) => send( "schedules.delete" , { ...options , id } ),
		},

		// The outside services that the lambdas of the page list under accounts. list gives each with
		// service, name, is_connected, level, wants and missing. connect asks the person: if it is not
		// connected yet, the host's own screen opens in place of the page, which is loaded again
		// after that, at the same view. It gives whether it is connected already.
		services: {
			list: async () => ( await send( "services.list" ) ).items,
			connect: async ( service ) => ( await send( "services.connect" , { service } ) ).is_connected,
			disconnect: async ( service ) => { await send( "services.disconnect" , { service } ); },
		},

		// log writes a line in the page's log. The level is debug, info, warn or error, and
		// fields can hold more about it.
		log: ( level , message , fields ) => send( "logs.write" , { level , message , ...fields && { fields } } ),

		// share opens the host's own screen of who has a doc.
		share: async ( collection , id ) => { await send( "page.share" , { collection , id } ); },

		// report opens the host's own form to report a problem. The person sees all that is sent, and
		// nothing of a doc is in it. askForAccess opens the one to ask for what this view is about, for
		// when a doc is not there or not shared with the person. The host never says which.
		report: async () => { await send( "page.report" ); },
		askForAccess: async () => { await send( "page.ask_access" ); },

		// copies opens the host's own screen to send somebody a copy of docs, and to take one. With a
		// collection and the ID of a doc, that doc is picked there already.
		copies: async ( collection , id ) => { await send( "page.copies" , id === undefined ? {} : { collection , id } ); },

		// The groups of this person. Members are a list of { account , can , until , manages }.
		groups: {
			create: ( name , members = [] ) => send( "groups.create" , { name , members } ),
			list: async () => ( await send( "groups.list" ) ).items,
			members: async ( id ) => ( await send( "groups.members" , { id } ) ).items,
			// change adds and changes members, and takes off whoever has null as can.
			change: async ( id , members ) => ( await send( "groups.change" , { id , members: [ members ].flat() } ) ).items,
			leave: async ( id ) => { await send( "groups.leave" , { id } ); },
			rename: async ( id , name ) => { await send( "groups.rename" , { id , name } ); },
			delete: async ( id ) => { await send( "groups.delete" , { id } ); },
			// open opens the host's own screen of all groups, or of one.
			open: async ( id ) => { await send( "page.groups" , { id } ); },
		},

		// A page that somebody opened with a link and no account has link: its kind, view or send,
		// with ends and box. It is null for everybody else.
		link: null,

		// Links for people with no account. make takes what one is for, and gives its id and its
		// address, which nobody can read again. That is { collection , id } for one doc, { group ,
		// collections } for all that a group has there, also later, or { collection , id , box } to
		// put something into a drop box. It can have view, where the link leads, ends, a time as a
		// text, and lambdas, which lets such a page call lambdas. The person is asked each time.
		links: {
			make: ( { box , id , ...what } = {} ) => send( "links.make" , { ...what , ...box ? { box , doc: id } : { id } } ),
			// list gives those for a doc, a group or a box, or all that this person can see.
			list: async ( { box , id , ...what } = {} ) => ( await send( "links.list" , { ...what , ...box ? { box } : { id } } ) ).items,
			stop: async ( id ) => { await send( "links.stop" , { id } ); },
		},

		// A drop box belongs to a doc. Whoever can read that can read what is in the box, and nobody
		// else. options can have ends, and most, the number of entries that it takes.
		boxes: {
			make: async ( collection , doc , options ) => ( await send( "boxes.make" , { ...options , collection , doc } ) ).id,
			list: async ( collection , doc ) => ( await send( "boxes.list" , { collection , doc } ) ).items,
			// close lets nothing more in. What is there stays.
			close: async ( box ) => { await send( "boxes.close" , { box } ); },
		},
		entries: {
			// add puts data into a box, 64 KB at most. In a page that a send link opened, it needs
			// only the data.
			add: async ( data , { collection , doc , box } = {} ) => ( await send( "entries.add" , { data , collection , doc , box } ) ).id,
			// list gives them with id, at, by, which is null for somebody with a link, and data.
			async list( collection , doc , box ) {
				const entries = [];
				let cursor;
				do {
					const part = await send( "entries.list" , { collection , doc , box , cursor } );
					entries.push( ...part.items );
					cursor = part.next;
				} while ( cursor );
				return entries;
			},
			delete: async ( box , ids ) => {
				const all = [ ids ].flat();
				for ( let at = 0; at < all.length; at += 500 ) await send( "entries.delete" , { box , ids: all.slice( at , at + 500 ) } );
			},
		},

		// notify tells people something, in the list under the bell and on their devices. to is me, an
		// account, { group }, or a list of those. It needs a title or a text, and can have link, a
		// view of this app that it opens, urgency, which is low, normal or high, doc, with collection
		// and id, so that only who can read it is told, until, a time after which nobody needs it, and
		// tag: a newer one with the same tag takes the place of the older. The host reads all of it.
		// plain is the text that is sent if the person did not say that apps may name what is in their
		// docs, so give both when text has something of a doc.
		notify: async ( notice ) => ( await send( "notices.send" , notice ) ).senders,

		// find gives the people and groups that this person can share with, each with kind, id and
		// name, by a part of the name. byId gives those with some IDs.
		people: {
			find: async ( text = "" ) => ( await send( "people.find" , { text } ) ).items,
			byId: async ( ids ) => ( await send( "people.find" , { ids } ) ).items,
		},

		// Dialogs over the whole window, with the name of the app. The page goes on once someone
		// has pressed a button. options can have yes and no, the texts of the buttons, and in
		// askText also value, what is in the field at first. Without an answer, askText gives
		// null.
		say: async ( text , options ) => { await send( "page.say" , { ...options , text } ); },
		ask: async ( text , options ) => ( await send( "page.ask" , { ...options , text } ) ).yes,
		askText: async ( text , options ) => ( await send( "page.ask_text" , { ...options , text } ) ).text,

		// saveFile gives a file to the person: a download, or the share sheet on an iPhone. It
		// takes the ID of a file or a Blob, and says whether it was saved.
		saveFile: async ( file , name ) => ( await send( "page.save_file" , { file , name } ) ).saved,

		// go moves to another view of this page. With replace, back does not lead to
		// the one before it. With back, it undoes the step that led here from that
		// view, or replaces the address if there was none, such as in a new tab.
		async go( view , { replace = false , back = false } = {} ) {
			( { view: library.view } = await send( "page.go" , { view , replace , back } ) );
		},

		// undo takes back what this person did last in this app, on any device, and redo does it
		// again. That is what the buttons in the bar do. They say whether there was something.
		undo: async () => ( await send( "page.undo" ) ).done,
		redo: async () => ( await send( "page.redo" ) ).done,

		// showHistory opens the list of what was done in this app. From there the person can see
		// how the app was after each of that. The page is loaded again for it and reads what was
		// there then, and whatever it changes fails with in_the_past.
		showHistory: async () => { await send( "page.history" ); },

		// Every change of a doc or a file can be undone without more. group makes one step of all
		// that the page changes while work runs, with a label that says what it was.
		async group( label , work ) {
			// One inside of another belongs to that.
			if ( grouped ) return work();
			grouped = { id: newId() , label };
			try { return await work(); } finally { grouped = null; }
		},

		// canUndo says whether what a verb does can be undone. Purging cannot.
		canUndo: async ( verb ) => ( await send( "host.describe" ) ).undoes.includes( verb ),

		// channel lets the pages that have the same doc or group open send each other what is not
		// saved, such as where somebody points. where is { collection , id } or { group }. send
		// takes a kind and data, 16 KB at most, and of one kind only the newest waits to be sent.
		// on hears a kind: work gets the data and { by , from } , an account and a tab of it. The
		// page that sends hears nothing of its own. options can have missed, for when some were
		// lost, and ended, for when the person cannot read it any more.
		channel,

		// here says who has a doc or a group open now, each with account and name, this person too.
		// work gets the list at once and each time that it changes. It gives a function that ends it.
		here,

		// After an undo or redo the page is loaded again, where it was. A page that calls onChange
		// is not. It gets a list of what changed, each with collection, id, deleted, and file for
		// a file, and shows it by itself. It hears of what others change too. It gives a function
		// that ends it.
		onChange( work ) {
			const stop = library.on( "change" , work );
			send( "page.listen" , { on: true } ).catch( reportError );
			return () => {
				stop();
				if ( listeners.change.size === 0 ) send( "page.listen" , { on: false } ).catch( reportError );
			};
		},

		// waiting gives what was changed here and is not saved yet, or needs an answer: a list with
		// id, at, state, and docs or lambda. The state is waiting, asks, refused or old. onOnline
		// calls work with { isOnline , waiting }, the number of these, when one of them changes. It
		// gives a function that ends that.
		waiting: async () => ( await send( "page.waiting" ) ).items,
		onOnline: ( work ) => library.on( "online" , work ),

		// unsaved says whether the page has something that is not saved, such as a text that is being
		// typed. The browser then asks before the tab is closed. When the person goes elsewhere in the
		// host, the page hears leave, and has two seconds to save it and to say that it is.
		unsaved( isSo ) {
			if ( isSo === hasUnsaved ) return;
			hasUnsaved = isSo;
			port?.postMessage( { unsaved: isSo } );
		},

		// mergeText puts two texts together that both began as `before`. Where both changed the same
		// place, both are in it.
		mergeText,

		// steps.add puts something that is only on the screen among what can be undone, such as a
		// choice that is not saved. undo and redo are functions.
		steps: {
			async add( { label = "" , undo , redo } ) {
				const step = newId();
				steps.set( step , { undo , redo } );
				await send( "page.step" , { step , label } );
			},
		},

		// What the shell does with the browser of the person. Each has to be listed under browser in the
		// config.yaml of the page: camera, microphone, location, follow_location, keep_awake or clipboard.
		// Each starts only right after the person pressed something, and fails with needs_press otherwise.
		// The first time in each app the person is asked, and a no fails with refused.
		//
		// camera opens a panel over the page. photo gives a File, upright and without the place it was taken
		// at, or null if the person closed it. video gives one too, 10 minutes at most, or if options has
		// collection and doc, it is sent there while it is recorded, and the answer is what files.put
		// gives. It has sound if the page lists microphone. code gives { text , kind } of a QR or bar code.
		// options can have front, for the camera on the side of the screen, name, and longest in seconds.
		camera: {
			photo: async ( options ) => ( await send( "camera.photo" , options ) ).file ?? null,
			video: async ( options ) => taken( await send( "camera.video" , options ) ),
			code: async ( options ) => {
				const { text , kind } = await send( "camera.code" , options );
				return text === undefined ? null : { text , kind };
			},
		},
		sound: { record: async ( options ) => taken( await send( "sound.record" , options ) ) },

		// place says where the person is: latitude, longitude, accuracy, altitude, speed in meters a second,
		// direction in degrees, and at. What is not known is null. follow calls work with each new one, and
		// with { is_lost: true } while it is not known. It gives a function that ends it. options can have
		// exact: false, which saves the battery, and ended, for when the person ended it or refused, with
		// the error if there is one.
		place: {
			once: ( options ) => send( "place.once" , options ),
			follow( work , { exact , ended } = {} ) {
				const stop = new AbortController();
				send( "place.follow" , { exact } , work , stop.signal ).then( () => null , ( error ) => error ).then( ( error ) => {
					if ( stop.signal.aborted ) return;
					if ( ended ) ended( error ); else if ( error ) reportError( error );
				});
				return () => stop.abort();
			},
		},

		// awake keeps the screen on while the page is open, also after the person comes back to the tab.
		awake: {
			on: async () => { await send( "awake.on" ); },
			off: async () => { await send( "awake.off" ); },
		},

		// fullScreen shows the page alone. on says with whole whether the browser has no bar of its own
		// either, which an iPhone cannot do.
		fullScreen: {
			on: () => send( "screen.full" ),
			off: async () => { await send( "screen.part" ); },
		},

		// back and forward do what the buttons in the bar do.
		back: async () => { await send( "page.back" ); },
		forward: async () => { await send( "page.forward" ); },

		// onTheme calls a function with the theme when it changes. Whatever has its colors from
		// CSS changes by itself.
		onTheme: ( work ) => library.on( "theme" , work ),

		// announce lets a screen reader say something that changed away from the focus.
		announce: async ( text ) => { await send( "page.announce" , { text } ); },

		// The bar of the host. A page that hides it draws its own buttons for what is in it.
		bar: {
			hide: async () => { await send( "page.bar" , { hidden: true } ); },
			show: async () => { await send( "page.bar" , { hidden: false } ); },
		},

		// Shortcuts have keys such as "n", "?" or "Mod+Shift+k", where Mod is Cmd on a Mac and
		// Ctrl elsewhere. The name is in language.yaml as shortcuts.<id>. Each person can choose
		// other keys, so the ones in list can differ. add fails with shortcut_taken if the host has
		// the keys. In a field, only keys with Mod and Escape count.
		shortcuts: {
			async add( { id , keys , run } ) {
				const shortcut = await send( "page.shortcuts" , { add: { id , keys: [ keys ].flat() } } );
				shortcuts.set( id , { id , keys: shortcut.keys , run } );
			},
			async remove( id ) {
				shortcuts.delete( id );
				await send( "page.shortcuts" , { remove: id } );
			},
			list: () => [ ...shortcuts.values() ].map( ( { id , keys } ) => ( { id , name: library.text( `shortcuts.${id}` ) , keys } ) ),
			// showList opens the list that ? opens.
			showList: async () => { await send( "page.shortcuts" , { show: true } ); },
		},

		// on calls a function when something happens: view, when back or forward led to another
		// view, leave, when the person goes elsewhere and something is unsaved, theme, online, change
		// after an undo, and access, with the name of a collection, when
		// other people have docs of it. It gives a function that ends it.
		on( event , listener ) {
			const all = Object.hasOwn( listeners , event ) ? listeners[ event ] : null;
			if ( !all ) throw new TypeError( `There is no event ${event}.` );
			all.add( listener );
			return () => { all.delete( listener ); };
		},

		// text gives a text of language.yaml, with each {name} in it replaced from
		// values.
		text: ( name , values ) => fillIn( texts , name , values ),
		// word gives one of the host's own, such as close, cancel or try_again.
		word: ( name , values ) => fillIn( words , name , values ),
	};

	addEventListener( "message" , hear );
	addEventListener( "keydown" , press );
	addEventListener( "error" , ( event ) => { if ( event instanceof ErrorEvent ) report( event.error , event ); } );
	addEventListener( "unhandledrejection" , ( { reason } ) => { report( reason ); } );
	// The shell is always the outermost one, also around a page that the browser kept.
	window.top.postMessage( { host: "ready" } , "*" );
	return library;
})();
