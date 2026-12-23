// The texts of the screens, from config/language.yaml.
const Text = {
     all: {},

     async load() {
          const answer = await fetch( "/_host/shell/language.json" );
          if ( !answer.ok ) throw new Error( "no texts" );
          this.all = await answer.json();
          for ( const element of document.querySelectorAll( "[data-i18n]" ) ) {
               const text = this.get( element.dataset.i18n );
               element.textContent = text;
               if ( text === "" ) element.hidden = true;
          }
     },

     // get gives a text, with each {name} in it replaced from values.
     get( name , values = {} ) {
          const text = this.all[ name ] ?? "";
          return text.replace( /\{([a-z_]+)\}/g , ( whole , key ) => values[ key ] ?? whole );
     },
};
