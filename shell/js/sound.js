// What is recorded for a page: sound alone, or a video with its sound.
const Sound = {
	record: ( page , input , about ) => Recording.open( page , input , about , { heading: "capture.sound_heading" , media: { audio: true } , kinds: Recording.SOUNDS , rate: { audioBitsPerSecond: Recording.SOUND_RATE } } ),
};

const Recording = {
	// How long one can be, and how often the browser hands over what there is, in milliseconds.
	LONGEST: 10 * 60 * 1000,
	EVERY: 1000,
	// In bits for each second.
	SOUND_RATE: 128_000,
	VIDEO_RATE: 2_500_000,
	// How much more than that a file can get. Browsers take the rate as a wish.
	SPARE: 1.5,
	SOUNDS: [ "audio/mp4" , "audio/webm;codecs=opus" , "audio/webm" , "audio/ogg;codecs=opus" ],
	VIDEOS: [ "video/mp4" , "video/webm;codecs=vp8,opus" , "video/webm" ],
	ENDINGS: { mp4: [ "m4a" , "mp4" ] , webm: [ "webm" , "webm" ] , ogg: [ "ogg" , "ogg" ] },

	// open shows the panel. With collection and doc, the file goes to the host while it is recorded, and
	// the page gets what is known of it. Without them it gets the file itself.
	async open( page , input , { act , signal } , { heading , media , kinds , rate } ) {
		if ( typeof MediaRecorder === "undefined" ) throw Capture.missing();
		const type = kinds.find( ( kind ) => MediaRecorder.isTypeSupported( kind ) );
		if ( !type ) throw Capture.missing();
		const longest = Math.min( this.LONGEST , Number.isFinite( input.longest ) && input.longest > 0 ? input.longest * 1000 : this.LONGEST );
		const isVideo = Boolean( media.video );
		const goes = ( input.doc ?? null ) !== null;
		if ( goes ) Docs.checkId( Docs.text( input , "doc" ) , "doc" );
		const most = Math.ceil( ( ( rate.videoBitsPerSecond ?? 0 ) + ( rate.audioBitsPerSecond ?? 0 ) ) / 8 * longest / 1000 * this.SPARE ) + 1024 * 1024;
		return Capture.show( page , heading , media , signal , ( { stream , body , buttons , say , done , fail , onClose } ) => {
			const clock = Build.make( "p" , "shell-capture-clock" );
			clock.setAttribute( "role" , "timer" );
			body.append( clock );
			let [ recorder , began , timer , growing , state ] = [ null , 0 , null , null , "ready" ];
			const parts = [];
			const showClock = () => {
				const time = began ? Math.min( Date.now() - began , longest ) : 0;
				const show = ( time ) => `${Math.floor( time / 60_000 )}:${String( Math.floor( time / 1000 ) % 60 ).padStart( 2 , "0" )}`;
				clock.textContent = `${show( time )} / ${show( longest )}`;
				if ( time >= longest ) stop();
			};
			const stop = () => {
				if ( recorder?.state === "recording" ) recorder.stop();
				clearInterval( timer );
			};
			onClose( () => {
				stop();
				if ( state !== "done" ) growing?.cancel();
				state = "closed";
			});
			const name = () => {
				const plain = type.split( ";" )[ 0 ];
				return Files.name( input.name ?? `${Text.get( isVideo ? "capture.video_name" : "capture.sound_name" )}.${this.ENDINGS[ plain.split( "/" )[ 1 ] ][ isVideo ? 1 : 0 ]}` );
			};
			const keep = async () => {
				state = "saving";
				buttons.replaceChildren();
				say( Text.get( goes ? "capture.saving" : "capture.ready" ) );
				const file = new File( parts , name() , { type: type.split( ";" )[ 0 ] } );
				if ( !goes ) return finish( { file } );
				try {
					// What was sent while it was recorded is not sent again. If that broke, all of it goes once more.
					const sent = growing && await growing.finish().catch( ( error ) => { console.warn( "The recording is sent again:" , error ); return null; } );
					growing = null;
					finish( sent ?? await Files.put( page , { collection: input.collection , doc: input.doc , file , copies: {} } , act , () => {} , signal ) );
				} catch ( error ) {
					if ( state === "closed" ) return;
					// It is only here now, so the person can try again or keep it on the device.
					say( Screen.sayingOf( error ) , true );
					buttons.replaceChildren( Build.button( Text.get( "pieces.try_again" ) , keep , "btn-primary" ) , Build.button( Text.get( "capture.keep_here" ) , () => { Dialogs.give( file ); fail( error ); } ) );
				}
			};
			const finish = ( result ) => {
				if ( state === "closed" ) return;
				state = "done";
				done( result );
			};
			const begin = () => {
				recorder = new MediaRecorder( stream , { mimeType: type , ...rate } );
				if ( goes ) growing = Files.grow( page , { collection: input.collection , doc: input.doc , name: name() , type , most } , act );
				recorder.addEventListener( "dataavailable" , ( { data } ) => {
					if ( data.size === 0 || state === "closed" ) return;
					parts.push( data );
					growing?.push( data );
				});
				recorder.addEventListener( "stop" , () => { if ( state === "recording" ) keep(); } );
				recorder.addEventListener( "error" , stop );
				recorder.start( this.EVERY );
				began = Date.now();
				state = "recording";
				timer = setInterval( showClock , 250 );
				body.classList.add( "is-recording" );
				say( Text.get( "capture.recording" ) );
				const end = Build.button( Text.get( "capture.stop" ) , () => { body.classList.remove( "is-recording" ); stop(); } , "btn-danger" );
				buttons.replaceChildren( end );
				end.focus();
			};
			showClock();
			buttons.append( Build.button( Text.get( "capture.begin" ) , begin , "btn-primary" ) );
		});
	},
};
