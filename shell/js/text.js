// The texts of the screens, from config/language.yaml.
const Text = {
	all: {},

	// addressOf gives where a JSON file is that belongs to this version of the shell.
	addressOf( name ) {
		return document.querySelector( "link[ rel = preload ]" ).href.replace( "/language." , `/${name}.` );
	},

	async load() {
		const answer = await fetch( this.addressOf( "language" ) );
		if ( !answer.ok ) throw new Error( "no texts" );
		this.all = await answer.json();
		for ( const element of document.querySelectorAll( "[data-i18n]" ) ) {
			const text = this.get( element.dataset.i18n );
			element.textContent = text;
			if ( text === "" ) element.hidden = true;
		}
	},

	// part gives every text of one part, by the rest of its name.
	part( name ) {
		return Object.fromEntries( Object.entries( this.all ).filter( ( [ one ] ) => one.startsWith( `${name}.` ) ).map( ( [ one , text ] ) => [ one.slice( name.length + 1 ) , text ] ) );
	},

	// get gives a text, with each {name} in it replaced from values.
	get( name , values = {} ) {
		const text = this.all[ name ] ?? "";
		return text.replace( /\{([a-z_]+)\}/g , ( whole , key ) => values[ key ] ?? whole );
	},
};
