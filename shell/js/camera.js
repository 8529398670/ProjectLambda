// The panel over a page for the camera and the microphone. It is code of the shell outside the frame,
// names the app, and hands back only what the person took.
const Capture = {
	// One at a time.
	isOpen: false,
	// end stops it if something else takes the panel.
	end: () => {},

	missing: () => Docs.failure( 501 , "not_supported" , "This browser cannot do this." ),

	// failureOf says why the browser gives nothing.
	failureOf( error ) {
		if ( error.name === "NotAllowedError" || error.name === "SecurityError" ) return Docs.failure( 403 , "refused" , "The browser does not let this site use it." );
		if ( error.name === "NotFoundError" || error.name === "OverconstrainedError" ) return Docs.failure( 404 , "no_device" , "There is no camera or microphone for this." );
		return Docs.failure( 409 , "in_use" , "The camera or the microphone cannot be used right now." );
	},

	// show opens the panel with a stream. `work` gets what it needs to fill it, and ends it with `done`. If
	// the person closes it, the page gets null.
	async show( page , heading , media , signal , work ) {
		if ( this.isOpen ) throw Docs.failure( 409 , "in_use" , "Another one is open." );
		if ( !navigator.mediaDevices?.getUserMedia ) throw this.missing();
		this.isOpen = true;
		const body = Build.make( "div" , "shell-capture" );
		const status = Build.line( Text.get( "capture.opening" ) , "mt-3" );
		status.setAttribute( "role" , "status" );
		const buttons = Build.buttons();
		const closers = [];
		let [ stream , failed , result , isClosed ] = [ null , null , { is_closed: true } , false ];
		const say = ( text , isProblem = false ) => {
			status.textContent = text;
			status.classList.toggle( "text-danger" , isProblem );
		};
		const close = () => Panel.close();
		const closed = Panel.show( Text.get( heading , { app: page.app.name } ) , body , status , buttons );
		const replaced = new Promise( ( resolve ) => { this.end = resolve; } );
		const stop = () => stream?.getTracks().forEach( ( track ) => track.stop() );
		Uses.hold( page , "capture" , close );
		signal.addEventListener( "abort" , close , { once: true } );
		const tools = {
			body , buttons , say,
			get stream() { return stream; },
			done: ( given ) => { result = given; close(); },
			fail: ( error ) => { failed = error; close(); },
			onClose: ( work ) => closers.push( work ),
			// turn takes another camera in place of this one.
			async turn( media ) {
				stop();
				stream = await navigator.mediaDevices.getUserMedia( media );
				if ( isClosed ) stop();
				return stream;
			},
		};
		const open = async () => {
			try {
				await tools.turn( media );
				if ( isClosed ) return;
				say( "" );
				await work( tools );
			} catch ( error ) {
				if ( isClosed ) return;
				failed = error instanceof HostError ? error : this.failureOf( error );
				// The browser asks nobody a second time, so the person has to know where that is changed.
				say( Text.get( { refused: "capture.refused" , no_device: "capture.no_device" , not_supported: "capture.not_supported" , no_reader: "capture.no_reader" }[ failed.code ] ?? "capture.in_use" ) , true );
			}
		};
		open();
		try {
			await Promise.race( [ closed , replaced ] );
		} finally {
			isClosed = true;
			this.end = () => {};
			for ( const work of closers ) work();
			stop();
			Uses.release( "capture" );
			this.isOpen = false;
		}
		Uses.hasTaken = !result.is_closed;
		if ( failed && result.is_closed ) throw failed;
		return result;
	},

	// picture is the live one in the panel.
	picture( stream , isOwn ) {
		const video = Build.make( "video" , "shell-capture-picture" );
		Object.assign( video , { autoplay: true , muted: true , playsInline: true , srcObject: stream } );
		video.setAttribute( "aria-label" , Text.get( "capture.picture" ) );
		video.classList.toggle( "is-mirrored" , isOwn );
		return video;
	},
};

const Camera = {
	QUALITY: 0.92,
	// The largest that is asked for, in pixels. A camera gives what it has.
	PHOTO: { width: { ideal: 4096 } , height: { ideal: 4096 } },
	VIDEO: { width: { ideal: 1280 } , height: { ideal: 720 } },
	// How often a picture is searched for a code, in milliseconds.
	LOOKS: 200,

	media: ( input , size ) => ( { facingMode: { ideal: input.front === true ? "user" : "environment" } , ...size } ),

	isFront( stream , input ) {
		const facing = stream.getVideoTracks()[ 0 ]?.getSettings().facingMode;
		return facing ? facing === "user" : input.front === true;
	},

	// turner is the button for the other camera, if there is one.
	async turner( input , tools , size , more , put ) {
		const found = await navigator.mediaDevices.enumerateDevices().catch( () => [] );
		if ( found.filter( ( { kind } ) => kind === "videoinput" ).length < 2 ) return null;
		return Build.button( Text.get( "capture.turn" ) , async () => {
			input.front = input.front !== true;
			await tools.turn( { video: this.media( input , size ) , ...more } );
			put();
		});
	},

	photo( page , asked , { signal } ) {
		const input = { ...asked };
		return Capture.show( page , "capture.photo_heading" , { video: this.media( input , this.PHOTO ) } , signal , async ( tools ) => {
			const { body , buttons , say , done } = tools;
			let [ video , shown ] = [ null , null ];
			const put = () => {
				video = Capture.picture( tools.stream , this.isFront( tools.stream , input ) );
				body.replaceChildren( video );
			};
			const forget = () => { if ( shown ) URL.revokeObjectURL( shown ); shown = null; };
			tools.onClose( forget );
			const turn = await this.turner( input , tools , this.PHOTO , {} , put );
			const live = () => {
				forget();
				say( "" );
				put();
				const take = Build.button( Text.get( "capture.take" ) , async () => {
					// The first picture can come a moment after the press.
					if ( video.readyState < 2 ) await new Promise( ( resolve ) => { video.addEventListener( "loadeddata" , resolve , { once: true } ); } );
					// What is drawn is upright, and has nothing in it but the picture.
					const canvas = Object.assign( document.createElement( "canvas" ) , { width: video.videoWidth , height: video.videoHeight } );
					canvas.getContext( "2d" ).drawImage( video , 0 , 0 );
					const blob = await new Promise( ( resolve ) => { canvas.toBlob( resolve , "image/jpeg" , this.QUALITY ); } );
					look( new File( [ blob ] , Files.name( input.name ?? `${Text.get( "capture.photo_name" )}.jpg` ) , { type: "image/jpeg" } ) );
				} , "btn-primary" );
				buttons.replaceChildren( take , ...turn ? [ turn ] : [] );
				take.focus();
			};
			const look = ( file ) => {
				shown = URL.createObjectURL( file );
				const picture = Build.make( "img" , "shell-capture-picture" );
				Object.assign( picture , { src: shown , alt: Text.get( "capture.taken" ) } );
				body.replaceChildren( picture );
				const use = Build.button( Text.get( "capture.use" ) , () => done( { file } ) , "btn-primary" );
				buttons.replaceChildren( use , Build.button( Text.get( "capture.once_more" ) , live ) );
				use.focus();
				say( Text.get( "capture.taken" ) );
			};
			live();
		});
	},

	// A video has its sound if the page lists the microphone too, and the person allows that.
	async video( page , asked , about ) {
		const input = { ...asked };
		let audio = false;
		if ( input.sound !== false && page.browser.includes( "microphone" ) ) {
			try {
				await Uses.ask( page , "microphone" , about.signal );
				audio = true;
			} catch ( error ) { if ( error.code !== "refused" ) throw error; }
		}
		const rate = { videoBitsPerSecond: Recording.VIDEO_RATE , ...audio && { audioBitsPerSecond: Recording.SOUND_RATE } };
		return Recording.open( page , input , about , { heading: "capture.video_heading" , media: { video: this.media( input , this.VIDEO ) , audio } , kinds: Recording.VIDEOS , rate } );
	},

	code( page , asked , { signal } ) {
		const input = { ...asked };
		return Capture.show( page , "capture.code_heading" , { video: this.media( input , this.VIDEO ) } , signal , async ( tools ) => {
			const find = await Codes.reader();
			let [ video , isOver ] = [ null , false ];
			const put = () => {
				video = Capture.picture( tools.stream , this.isFront( tools.stream , input ) );
				tools.body.replaceChildren( video );
			};
			put();
			tools.onClose( () => { isOver = true; } );
			const turn = await this.turner( input , tools , this.VIDEO , {} , put );
			if ( turn ) tools.buttons.append( turn );
			tools.say( Text.get( "capture.searching" ) );
			while ( !isOver ) {
				const found = video.readyState >= 2 ? await find( video ).catch( () => null ) : null;
				if ( found && !isOver ) return tools.done( found );
				await new Promise( ( resolve ) => { setTimeout( resolve , this.LOOKS ); } );
			}
		});
	},
};
