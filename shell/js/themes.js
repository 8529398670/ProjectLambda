// The colors of every screen. A theme is a mode and two to four colors, and all others follow
// from those. Each one that is read is moved until it stands out from what it is on.
//
// This is loaded before anything is drawn, so that the first picture has the right colors.
const Themes = {
	KEPT: "theme",

	BUILT_IN: [
		{ id: "default" , mode: "light" , accent: "#1f5fd6" , second: "#0b7a75" },
		{ id: "ocean" , mode: "light" , accent: "#0b7285" , second: "#bd5418" , background: "#eef6f8" , surface: "#ffffff" },
		{ id: "forest" , mode: "light" , accent: "#28843b" , second: "#8a6a12" , background: "#f1f6ef" , surface: "#ffffff" },
		{ id: "sepia" , mode: "light" , accent: "#9c5a1c" , second: "#2f6f6a" , background: "#f6f0e4" , surface: "#fbf7ef" },
		{ id: "grape" , mode: "light" , accent: "#7048c8" , second: "#c0267e" , background: "#f5f2fc" , surface: "#ffffff" },
		{ id: "pink" , mode: "light" , accent: "#c2255c" , second: "#6b3fc0" , background: "#fdf0f5" , surface: "#ffffff" },
		{ id: "wsu" , mode: "light" , accent: "#046a38" , second: "#cba052" , background: "#f2f1f0" , surface: "#ffffff" },
		{ id: "osu" , mode: "light" , accent: "#ba0c2f" , second: "#646a6e" , background: "#f6f7f8" , surface: "#ffffff" },
		{ id: "cerise" , mode: "dark" , accent: "#f06595" , second: "#ffa8d0" , background: "#1f0d16" , surface: "#2a1220" },
		{ id: "midnight" , mode: "dark" , accent: "#8c7cff" , second: "#ffb86b" , background: "#0e1020" , surface: "#171a30" },
		{ id: "slate" , mode: "dark" , accent: "#4fb3a9" , second: "#e6b450" , background: "#15191e" , surface: "#1d232a" },
	],

	// What a theme can leave out, and what the others start from.
	MODES: {
		light: { background: "#f7f8fa" , surface: "#ffffff" , text: "#212529" , danger: "#dc3545" },
		dark: { background: "#101215" , surface: "#191c21" , text: "#dee2e6" , danger: "#ef6b75" },
	},

	// By how much a text and the edge of a field stand out at least, as WCAG 2.2 counts it.
	TEXT: 4.5,
	EDGE: 3,

	// What is read on what. `check` looks at each of them.
	PAIRS: [
		...[ "text" , "muted" , "link" , "second_ink" , "danger" ].flatMap( ( front ) => [ "background" , "surface" , "bar" ].map( ( back ) => [ front , back , "TEXT" ] ) ),
		[ "accent_text" , "accent" , "TEXT" ],
		[ "accent_text" , "accent_strong" , "TEXT" ],
		[ "second_text" , "second" , "TEXT" ],
		[ "danger_text" , "danger" , "TEXT" ],
		...[ "background" , "surface" , "bar" ].map( ( back ) => [ "edge" , back , "EDGE" ] ),
	],

	// The person's own themes, and the one in use.
	own: [],
	current: null,

	// start draws with what this browser had last.
	start() {
		this.read();
		// Another tab changed it.
		addEventListener( "storage" , ( { key } ) => { if ( key === this.KEPT ) this.read(); } );
	},

	read() {
		let kept = null;
		try { kept = JSON.parse( localStorage.getItem( this.KEPT ) ); } catch {
			// Without it, or if it cannot be read, it is the usual one.
		}
		this.use( this.isGood( kept ) ? kept : this.BUILT_IN[ 0 ] );
	},

	isGood( theme ) {
		const isColor = ( color ) => /^#[0-9a-f]{6}$/.test( color );
		return Object.hasOwn( this.MODES , theme?.mode ?? "" ) && isColor( theme.accent ) && isColor( theme.second )
			&& [ theme.background , theme.surface ].every( ( color ) => ( color ?? null ) === null || isColor( color ) );
	},

	// take uses what the account says. Before setup there is none.
	take( look ) {
		if ( !look ) return;
		this.own = look.themes.filter( ( theme ) => this.isGood( theme ) );
		const theme = this.find( look.theme );
		if ( JSON.stringify( theme ) !== JSON.stringify( this.current ) ) this.use( theme );
		this.keep();
	},

	// keep remembers it in this browser for the next start.
	keep() {
		try {
			if ( this.current.id === this.BUILT_IN[ 0 ].id ) localStorage.removeItem( this.KEPT );
			else localStorage.setItem( this.KEPT , JSON.stringify( this.current ) );
		} catch {
			// Then the next start begins with the usual one for a moment.
		}
	},

	// forget is for a browser in which nobody is signed in any more.
	forget() {
		this.own = [];
		this.use( this.BUILT_IN[ 0 ] );
		this.keep();
	},

	all() {
		return [ ...this.BUILT_IN , ...this.own ];
	},

	find( id ) {
		return this.all().find( ( theme ) => theme.id === id ) ?? this.BUILT_IN[ 0 ];
	},

	name( theme ) {
		return theme.name ?? Text.get( `look.theme_${theme.id}` );
	},

	// use draws everything with a theme, the page that is open too.
	use( theme ) {
		this.current = theme;
		this.draw( theme , document.documentElement );
		if ( typeof Frame === "object" ) Frame.tell( { event: "theme" , theme: this.forPage() } );
	},

	draw( theme , element ) {
		if ( theme.mode === "dark" ) element.dataset.bsTheme = "dark"; else delete element.dataset.bsTheme;
		for ( const [ name , color ] of Object.entries( this.colors( theme ) ) ) element.style.setProperty( `--host-${name.replaceAll( "_" , "-" )}` , color );
	},

	forPage() {
		return { mode: this.current.mode , colors: this.colors( this.current ) };
	},

	// save keeps the choice in the account. What is seen changes at once, and back again if it
	// cannot be saved.
	async save( id , own = this.own ) {
		const before = [ this.current , this.own ];
		this.own = own;
		this.use( this.find( id ) );
		try {
			this.take( await Transport.send( "look.save" , { theme: this.current.id , themes: own } ) );
		} catch ( error ) {
			this.own = before[ 1 ];
			this.use( before[ 0 ] );
			throw error;
		}
	},

	colors( theme ) {
		const mode = this.MODES[ theme.mode ];
		const { accent , second } = theme;
		const surface = this.mix( second , theme.surface ?? mode.surface , 1.75 );
		const background = this.mix( second , theme.background ?? mode.background , 3.5 );
		const bar = this.mix( second , theme.surface ?? mode.surface , 10 );
		const grounds = [ background , surface , bar ];
		const text = this.move( mode.text , grounds , this.TEXT );
		const danger = this.move( this.mix( accent , mode.danger , 12 ) , grounds , this.TEXT );
		const accentText = this.on( accent );
		return {
			text,
			muted: this.move( this.mix( text , surface , 73 ) , grounds , this.TEXT ),
			link: this.move( accent , grounds , this.TEXT ),
			accent,
			accent_text: accentText,
			accent_strong: this.mix( accentText === "#ffffff" ? "#000000" : "#ffffff" , accent , 16 ),
			second,
			second_text: this.on( second ),
			second_ink: this.move( second , grounds , this.TEXT ),
			danger,
			danger_text: this.on( danger ),
			background,
			surface,
			bar,
			border: this.mix( text , surface , 20 ),
			edge: this.move( this.mix( text , surface , 45 ) , grounds , this.EDGE ),
		};
	},

	// check gives the pairs that are too close to each other. There are some only if the
	// background and the cards are too different for any color to be read on both.
	check( theme ) {
		const colors = this.colors( theme );
		return this.PAIRS.map( ( [ front , back , least ] ) => ( { front , back , ratio: this.contrast( colors[ front ] , colors[ back ] ) , least: this[ least ] } ) )
			.filter( ( { ratio , least } ) => ratio < least );
	},

	// mix has `percent` of the first color, and the rest of the other one.
	mix( over , under , percent ) {
		const parts = [ 1 , 3 , 5 ].map( ( at ) => {
			const [ a , b ] = [ over , under ].map( ( color ) => parseInt( color.slice( at , at + 2 ) , 16 ) );
			return Math.round( ( a * percent + b * ( 100 - percent ) ) / 100 ).toString( 16 ).padStart( 2 , "0" );
		} );
		return `#${parts.join( "" )}`;
	},

	// on gives black or white, whichever is read better on a color.
	on( color ) {
		return this.contrast( color , "#ffffff" ) >= this.contrast( color , "#000000" ) ? "#ffffff" : "#000000";
	},

	// move takes a color toward black or white, no further than it needs, until it stands out
	// from every ground.
	move( color , grounds , least ) {
		const worst = ( tried ) => Math.min( ...grounds.map( ( ground ) => this.contrast( tried , ground ) ) );
		let best = color;
		for ( let percent = 0 ; percent <= 100 ; percent += 2 ) {
			for ( const end of [ "#000000" , "#ffffff" ] ) {
				const tried = this.mix( end , color , percent );
				if ( worst( tried ) >= least ) return tried;
				if ( worst( tried ) > worst( best ) ) best = tried;
			}
		}
		return best;
	},

	luminance( color ) {
		const part = ( at ) => {
			const value = parseInt( color.slice( at , at + 2 ) , 16 ) / 255;
			return value <= 0.04045 ? value / 12.92 : ( ( value + 0.055 ) / 1.055 ) ** 2.4;
		};
		return 0.2126 * part( 1 ) + 0.7152 * part( 3 ) + 0.0722 * part( 5 );
	},

	contrast( one , other ) {
		const [ low , high ] = [ this.luminance( one ) , this.luminance( other ) ].sort( ( a , b ) => a - b );
		return ( high + 0.05 ) / ( low + 0.05 );
	},
};

Themes.start();
