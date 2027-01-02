// Where the person is, for a page that lists it. The host never gets it from here.
const Place = {
	// For how long one answer is waited for, in milliseconds, and how old it can be.
	WAITS: 30_000,
	OLDEST: 10_000,
	// What lets a page follow it.
	features: [ "follow_location" ],

	// The page that follows it, and how that ends.
	page: null,
	stop: () => {},

	start() {
		// A hidden tab gets nothing, and some browsers do not go on by themselves.
		document.addEventListener( "visibilitychange" , () => { if ( this.page && !document.hidden ) this.again?.(); } );
	},

	check() {
		if ( !navigator.geolocation ) throw Docs.failure( 501 , "not_supported" , "This browser does not know where it is." );
	},

	options: ( { exact = true , oldest } ) => ( { enableHighAccuracy: exact !== false , timeout: Place.WAITS , maximumAge: oldest ?? 0 } ),

	show( { coords: { latitude , longitude , accuracy , altitude , speed , heading } , timestamp } ) {
		// It is not a number for somebody who stands still.
		const direction = Number.isFinite( heading ) ? heading : null;
		return { latitude , longitude , accuracy , altitude: altitude ?? null , speed: speed ?? null , direction , at: new Date( timestamp ).toISOString() };
	},

	failure( { code } ) {
		if ( code === 1 ) return Docs.failure( 403 , "refused" , "The browser does not say where it is." );
		return Docs.failure( 409 , "no_place" , "The browser does not know where it is right now." );
	},

	once( page , { exact } ) {
		this.check();
		return new Promise( ( resolve , reject ) => {
			navigator.geolocation.getCurrentPosition( ( found ) => resolve( this.show( found ) ) , ( error ) => reject( this.failure( error ) ) , this.options( { exact , oldest: this.OLDEST } ) );
		});
	},

	// follow goes on until the page or the person ends it. Only one page can be open, and a second
	// call takes the place of the first.
	follow( page , { exact } , { tell , signal } ) {
		this.check();
		this.stop();
		return new Promise( ( resolve , reject ) => {
			let watch = null;
			const end = ( done ) => {
				if ( watch === null ) return;
				navigator.geolocation.clearWatch( watch );
				watch = null;
				Uses.release( "place" );
				Object.assign( this , { page: null , stop: () => {} , again: null } );
				this.showBar();
				done();
			};
			const begin = () => {
				if ( watch !== null ) navigator.geolocation.clearWatch( watch );
				watch = navigator.geolocation.watchPosition( ( found ) => tell( this.show( found ) ) , ( error ) => {
					// It can be known again a moment later, such as after a tunnel.
					if ( error.code === 1 ) end( () => reject( this.failure( error ) ) ); else tell( { is_lost: true } );
				} , this.options( { exact } ) );
			};
			begin();
			const stop = () => end( () => resolve( { ended: true } ) );
			Object.assign( this , { page , stop , again: begin } );
			Uses.hold( page , "place" , stop );
			signal.addEventListener( "abort" , stop , { once: true } );
			this.showBar();
		});
	},

	// The bar says so for as long as it goes on, also for a page that hides it.
	showBar() {
		document.getElementById( "bar-place" ).hidden = !this.page;
		Bar.hide( Bar.isAway );
		if ( this.page ) Screen.announce( Text.get( "uses.following" ) );
	},
};
