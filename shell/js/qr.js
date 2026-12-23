// QR codes, for getting a link onto a phone.
const Qr = {
     // Black on white whatever the colors of the screen, with a margin of four
     // squares, because cameras need both.
     draw( canvas , text ) {
          const code = qrcode( 0 , "M" );
          code.addData( text );
          code.make();
          const margin = 4;
          const scale = 6;
          const count = code.getModuleCount();
          canvas.width = canvas.height = ( count + margin * 2 ) * scale;
          const context = canvas.getContext( "2d" );
          context.fillStyle = "#ffffff";
          context.fillRect( 0 , 0 , canvas.width , canvas.height );
          context.fillStyle = "#000000";
          for ( let row = 0; row < count; row++ ) {
               for ( let column = 0; column < count; column++ ) {
                    if ( code.isDark( row , column ) ) context.fillRect( ( column + margin ) * scale , ( row + margin ) * scale , scale , scale );
               }
          }
     },
};
