-- Thin Ada binding to the Lovelacer C ABI (featureset E3).
-- Link with liblovelacer and include/lovelacer.h via Interfaces.C.

pragma Ada_2012;

with Interfaces.C;
with Interfaces.C.Strings;
with System;

package Lovelacer is

   subtype C_Int is Interfaces.C.int;
   subtype C_Unsigned is Interfaces.C.unsigned;

   OK                 : constant C_Int := 0;
   ERR                : constant C_Int := 1;
   ERR_UNKNOWN_UNIT   : constant C_Int := 2;
   ERR_BUDGET         : constant C_Int := 3;
   ERR_STRATEGY       : constant C_Int := 4;
   ERR_CONFIG         : constant C_Int := 5;
   DEGRADED           : constant C_Int := 10;

   STRATEGY_SUBPROCESS : constant C_Int := 0;
   STRATEGY_CONTRACTS  : constant C_Int := 1;
   STRATEGY_CHECKPOINT : constant C_Int := 2;
   STRATEGY_INTEGRITY  : constant C_Int := 3;

   TERMINAL_ABORT        : constant C_Int := 0;
   TERMINAL_RETURN_ERROR : constant C_Int := 1;
   TERMINAL_DEGRADE      : constant C_Int := 2;

   type Config is record
      Strategy       : C_Int := STRATEGY_SUBPROCESS;
      Restart_Budget : C_Unsigned := 3;
      Terminal       : C_Int := TERMINAL_ABORT;
      Backoff_Ms     : C_Unsigned := 50;
      In_Process     : C_Int := 0;
   end record
     with Convention => C;

   type Unit_Fn is access function (Userdata : System.Address) return C_Int
     with Convention => C;

   type Engine is new System.Address;

   procedure Config_Default (Out_Config : out Config)
     with Import, Convention => C, External_Name => "lovelacer_config_default";

   function Register_Unit
     (Name     : Interfaces.C.Strings.chars_ptr;
      Entry_Fn : Unit_Fn;
      Userdata : System.Address) return C_Int
     with Import, Convention => C, External_Name => "lovelacer_register_unit";

   function Maybe_Run_Worker return C_Int
     with Import, Convention => C, External_Name => "lovelacer_maybe_run_worker";

   function Engine_New (Cfg : access constant Config) return Engine
     with Import, Convention => C, External_Name => "lovelacer_engine_new";

   function Engine_From_Kdl (Path : Interfaces.C.Strings.chars_ptr) return Engine
     with Import, Convention => C, External_Name => "lovelacer_engine_from_kdl";

   procedure Engine_Free (Eng : Engine)
     with Import, Convention => C, External_Name => "lovelacer_engine_free";

   function Run_Unit
     (Eng          : Engine;
      Name         : Interfaces.C.Strings.chars_ptr;
      Restarts_Out : access C_Unsigned) return C_Int
     with Import, Convention => C, External_Name => "lovelacer_run_unit";

end Lovelacer;
