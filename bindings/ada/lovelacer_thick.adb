-- Thick Ada body (featureset E3).

with Interfaces.C.Strings;
with System;

package body Lovelacer.Thick is

   use type Interfaces.C.int;

   function Create
     (Strategy       : Interfaces.C.int := Lovelacer.STRATEGY_SUBPROCESS;
      Restart_Budget : Interfaces.C.unsigned := 3;
      Terminal       : Interfaces.C.int := Lovelacer.TERMINAL_RETURN_ERROR;
      In_Process     : Boolean := False) return Handle
   is
      Cfg : aliased Lovelacer.Config;
      Eng : Lovelacer.Engine;
      H   : Handle;
   begin
      Lovelacer.Config_Default (Cfg);
      Cfg.Strategy := Strategy;
      Cfg.Restart_Budget := Restart_Budget;
      Cfg.Terminal := Terminal;
      if In_Process then
         Cfg.In_Process := 1;
      else
         Cfg.In_Process := 0;
      end if;
      Eng := Lovelacer.Engine_New (Cfg'Access);
      if Eng = Lovelacer.Engine (System.Null_Address) then
         raise Lovelacer_Error with "engine_new failed";
      end if;
      H.Eng := Eng;
      return H;
   end Create;

   procedure Destroy (Eng : in out Handle) is
   begin
      if Eng.Eng /= Lovelacer.Engine (System.Null_Address) then
         Lovelacer.Engine_Free (Eng.Eng);
         Eng.Eng := Lovelacer.Engine (System.Null_Address);
      end if;
   end Destroy;

   procedure Run
     (Eng      : Handle;
      Unit     : String;
      Restarts : out Interfaces.C.unsigned)
   is
      Name : Interfaces.C.Strings.chars_ptr :=
        Interfaces.C.Strings.New_String (Unit);
      Code : Interfaces.C.int;
      Out_Restarts : aliased Interfaces.C.unsigned := 0;
   begin
      if Eng.Eng = Lovelacer.Engine (System.Null_Address) then
         Interfaces.C.Strings.Free (Name);
         raise Lovelacer_Error with "null engine";
      end if;
      Code := Lovelacer.Run_Unit (Eng.Eng, Name, Out_Restarts'Access);
      Interfaces.C.Strings.Free (Name);
      Restarts := Out_Restarts;
      if Code /= Lovelacer.OK and then Code /= Lovelacer.DEGRADED then
         raise Lovelacer_Error with "run_unit failed";
      end if;
   end Run;

end Lovelacer.Thick;
