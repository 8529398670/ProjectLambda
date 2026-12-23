// The home screen: every app that the person can open.
const Home = {
     show( apps ) {
          document.getElementById( "home-apps" ).replaceChildren( ...apps.map( ( app ) => this.tile( app ) ) );
          document.getElementById( "home-empty" ).hidden = apps.length > 0;
          Screen.show( "home" );
     },

     tile( app ) {
          const link = document.createElement( "a" );
          link.className = "shell-app";
          link.href = "/" + app.slug;

          const mark = document.createElement( "span" );
          mark.className = "shell-mark";
          if ( app.color ) {
               mark.style.backgroundColor = app.color;
               mark.style.color = this.isLight( app.color ) ? "#000000" : "#ffffff";
          }
          const icon = document.createElement( "i" );
          icon.classList.add( "bi" , "bi-" + ( app.icon ?? "app" ) );
          icon.setAttribute( "aria-hidden" , "true" );
          mark.append( icon );

          const words = document.createElement( "span" );
          words.className = "shell-app-words";
          const name = document.createElement( "strong" );
          name.textContent = app.name;
          words.append( name );
          if ( app.description ) {
               const description = document.createElement( "span" );
               description.className = "text-body-secondary small";
               description.textContent = app.description;
               words.append( description );
          }
          link.append( mark , words );
          return link;
     },

     // isLight says whether black can be read better on a color than white, by the
     // contrast rule of WCAG.
     isLight( color ) {
          const part = ( start ) => {
               const value = parseInt( color.slice( start , start + 2 ) , 16 ) / 255;
               return value <= 0.04045 ? value / 12.92 : ( ( value + 0.055 ) / 1.055 ) ** 2.4;
          };
          return 0.2126 * part( 1 ) + 0.7152 * part( 3 ) + 0.0722 * part( 5 ) > 0.179;
     },
};
