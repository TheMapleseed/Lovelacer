-- Thick Ada helpers over the thin C ABI (featureset E3).

pragma Ada_2012;

with Interfaces.C;
with Lovelacer;
with System;

package Lovelacer.Thick is

   Lovelacer_Error : exception;

   type Handle is limited private;

   function Create
     (Strategy       : Interfaces.C.int := Lovelacer.STRATEGY_SUBPROCESS;
      Restart_Budget : Interfaces.C.unsigned := 3;
      Terminal       : Interfaces.C.int := Lovelacer.TERMINAL_RETURN_ERROR;
      In_Process     : Boolean := False) return Handle;

   procedure Destroy (Eng : in out Handle);

   procedure Run
     (Eng      : Handle;
      Unit     : String;
      Restarts : out Interfaces.C.unsigned);

private
   type Handle is record
      Eng : Lovelacer.Engine := Lovelacer.Engine (System.Null_Address);
   end record;

end Lovelacer.Thick;
